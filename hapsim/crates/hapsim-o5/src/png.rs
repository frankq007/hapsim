//! PNG codecs for O5.
//!
//! Two directions, deliberately asymmetric:
//!
//! * [`encode_d1_png`] mirrors the D1 frame sink profile byte for byte:
//!   8-bit RGBA, colour type 6, non-interlaced, filter=None on every row,
//!   stored deflate (`78 01`), only IHDR/IDAT/IEND.  Replay output therefore
//!   equals the recording frame bytes and existing `png_sample.py` /
//!   `sha256sum` / `cmp` tooling reads it unchanged.
//! * [`decode_d1_png`] accepts exactly that profile (plus the general zlib
//!   stream inside IDAT), bounded by the same dimension/pixel/byte limits.
//!   Anything else is a typed `frame-decode-failed`, never a partial decode.
//! * [`decode_guest_png`] is the recording-side decoder for real device
//!   screenshots (8-bit, colour type 0/2/4/6, all five row filters).  It never
//!   runs on fixture input: replay only consumes the D1 profile.

use std::io::Read;

use crc32fast::hash as crc32;

use crate::{O5Error, FRAME_DECODE_FAILED, FRAME_SIZE_INVALID};

/// One decoded frame: straight RGBA8 rows, no filter bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Frame {
    pub fn pixels(&self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

/// D1 limits, reused verbatim (DESIGN §P7-A §5 / DESIGN §D1).
pub const FRAME_MAX_DIM: u32 = 4096;
pub const FRAME_MAX_PIXELS: u64 = 2_097_152;
pub const FRAME_MAX_PNG_BYTES: usize = 2 * 1024 * 1024;
/// Pixel bytes only (w*h*4); the filter-byte overhead is separate.
pub const FRAME_MAX_PIXEL_BYTES: usize = 8 * 1024 * 1024;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

fn decode_fail(detail: impl Into<String>) -> O5Error {
    O5Error::invalid(FRAME_DECODE_FAILED, detail)
}

fn size_fail(detail: impl Into<String>) -> O5Error {
    O5Error::invalid(FRAME_SIZE_INVALID, detail)
}

/// Validate the D1 dimension contract for an encoded frame.
pub fn check_dimensions(width: u32, height: u32) -> Result<(), O5Error> {
    if width < 1 || height < 1 || width > FRAME_MAX_DIM || height > FRAME_MAX_DIM {
        return Err(size_fail(format!(
            "{width}x{height}: each side must be 1..={FRAME_MAX_DIM}"
        )));
    }
    let pixels = width as u64 * height as u64;
    if pixels > FRAME_MAX_PIXELS {
        return Err(size_fail(format!(
            "{width}x{height}: {pixels} pixels exceeds {FRAME_MAX_PIXELS}"
        )));
    }
    if pixels * 4 > FRAME_MAX_PIXEL_BYTES as u64 {
        return Err(size_fail(format!(
            "{width}x{height}: RGBA exceeds {FRAME_MAX_PIXEL_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Encode RGBA8 rows as the D1 PNG profile.
pub fn encode_d1_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, O5Error> {
    check_dimensions(width, height)?;
    let row = width as usize * 4;
    let expected = row
        .checked_mul(height as usize)
        .ok_or_else(|| size_fail("frame size overflow"))?;
    if rgba.len() != expected {
        return Err(size_fail(format!(
            "pixel buffer is {} bytes, expected {expected}",
            rgba.len()
        )));
    }
    let raw_len = height as usize * (row + 1);
    let blocks = raw_len.div_ceil(65535);
    let zlen = 2 + raw_len + blocks * 5 + 4;
    let total = 8 + (12 + 13) + (12 + zlen) + (12 + 0);
    if total > FRAME_MAX_PNG_BYTES {
        return Err(size_fail(format!(
            "encoded PNG would be {total} bytes (limit {FRAME_MAX_PNG_BYTES})"
        )));
    }

    let mut raw = Vec::with_capacity(raw_len);
    for y in 0..height as usize {
        raw.push(0); // filter: None
        raw.extend_from_slice(&rgba[y * row..(y + 1) * row]);
    }

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&SIGNATURE);
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // colour type RGBA
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    write_chunk(&mut out, b"IHDR", &ihdr);

    let mut idat = Vec::with_capacity(zlen);
    idat.push(0x78);
    idat.push(0x01);
    let mut pos = 0usize;
    while pos < raw_len {
        let n = (raw_len - pos).min(65535);
        let final_block = pos + n == raw_len;
        idat.push(u8::from(final_block));
        idat.extend_from_slice(&(n as u16).to_le_bytes());
        idat.extend_from_slice(&(!(n as u16)).to_le_bytes());
        idat.extend_from_slice(&raw[pos..pos + n]);
        pos += n;
    }
    idat.extend_from_slice(&adler32(&raw).to_be_bytes());
    write_chunk(&mut out, b"IDAT", &idat);
    write_chunk(&mut out, b"IEND", &[]);
    debug_assert_eq!(out.len(), total);
    Ok(out)
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, O5Error> {
    let slice = bytes
        .get(at..at + 4)
        .ok_or_else(|| decode_fail("truncated PNG"))?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Decode the D1 PNG profile.  `budget_left` is the remaining total-decode
/// allowance across the fixture; it is decremented by the pixel bytes.
pub fn decode_d1_png(bytes: &[u8], budget_left: &mut usize) -> Result<Frame, O5Error> {
    if bytes.len() > FRAME_MAX_PNG_BYTES {
        return Err(size_fail(format!(
            "PNG is {} bytes (limit {FRAME_MAX_PNG_BYTES})",
            bytes.len()
        )));
    }
    if bytes.len() < 8 || bytes[..8] != SIGNATURE {
        return Err(decode_fail("not a PNG"));
    }
    let mut at = 8usize;
    let mut ihdr: Option<(u32, u32)> = None;
    let mut idat = Vec::new();
    let mut saw_iend = false;
    while at < bytes.len() {
        if saw_iend {
            return Err(decode_fail("bytes after IEND"));
        }
        if bytes.len() - at < 12 {
            return Err(decode_fail("truncated chunk header"));
        }
        let len = read_u32(bytes, at)? as usize;
        if len > FRAME_MAX_PNG_BYTES || len > bytes.len() - at - 12 {
            return Err(decode_fail("chunk length exceeds the file"));
        }
        let kind = &bytes[at + 4..at + 8];
        let data = &bytes[at + 8..at + 8 + len];
        let crc_at = at + 8 + len;
        let crc = read_u32(bytes, crc_at)?;
        if crc32(&bytes[at + 4..crc_at]) != crc {
            return Err(decode_fail("chunk CRC mismatch"));
        }
        match kind {
            b"IHDR" => {
                if ihdr.is_some() || at != 8 || len != 13 {
                    return Err(decode_fail("IHDR not the first and only header"));
                }
                let width = read_u32(data, 0)?;
                let height = read_u32(data, 4)?;
                let bit_depth = data[8];
                let colour = data[9];
                let compression = data[10];
                let filter = data[11];
                let interlace = data[12];
                if bit_depth != 8 || colour != 6 || compression != 0 || filter != 0 || interlace != 0
                {
                    return Err(decode_fail(
                        "only 8-bit RGBA non-interlaced is a D1 frame",
                    ));
                }
                check_dimensions(width, height)?;
                ihdr = Some((width, height));
            }
            b"IDAT" => {
                idat.extend_from_slice(data);
            }
            b"IEND" => {
                if idat.is_empty() {
                    return Err(decode_fail("missing IDAT"));
                }
                if len != 0 {
                    return Err(decode_fail("IEND carries data"));
                }
                saw_iend = true;
            }
            _ => {
                return Err(decode_fail(format!(
                    "unexpected chunk {:?} (D1 profile has only IHDR/IDAT/IEND)",
                    String::from_utf8_lossy(kind)
                )))
            }
        }
        at = crc_at + 4;
    }
    if !saw_iend {
        return Err(decode_fail("missing IEND"));
    }
    let (width, height) = ihdr.ok_or_else(|| decode_fail("missing IHDR"))?;
    let row = width as usize * 4;
    let expected = height as usize * (row + 1);
    let pixel_bytes = row * height as usize;
    if pixel_bytes > *budget_left {
        return Err(decode_fail("total decoded budget exhausted"));
    }
    if idat.len() < 2 || idat[0] != 0x78 || idat[1] != 0x01 {
        return Err(decode_fail("IDAT is not a D1 stored-deflate stream"));
    }
    let mut decoder = flate2::read::ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::new();
    (&mut decoder)
        .take(expected as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|err| decode_fail(format!("zlib: {err}")))?;
    if raw.len() != expected {
        return Err(decode_fail(format!(
            "decompressed {} bytes, expected {expected}",
            raw.len()
        )));
    }
    let mut rgba = Vec::with_capacity(pixel_bytes);
    for y in 0..height as usize {
        let start = y * (row + 1);
        if raw[start] != 0 {
            return Err(decode_fail(format!(
                "row {y} filter is {}, only None is a D1 frame",
                raw[start]
            )));
        }
        rgba.extend_from_slice(&raw[start + 1..start + 1 + row]);
    }
    *budget_left -= pixel_bytes;
    Ok(Frame {
        width,
        height,
        rgba,
    })
}

/// Recording-side decoder for a real device screenshot: 8-bit, non-interlaced,
/// colour type 0/2/4/6 and all five filters.  Not used on fixture input.
pub fn decode_guest_png(bytes: &[u8]) -> Result<Frame, O5Error> {
    if bytes.len() < 8 || bytes[..8] != SIGNATURE {
        return Err(decode_fail("screenshot is not a PNG"));
    }
    let mut at = 8usize;
    let (width, height, channels) = {
        let len = read_u32(bytes, at)? as usize;
        if len != 13 || len > bytes.len() - at - 12 {
            return Err(decode_fail("guest PNG has no valid IHDR"));
        }
        let kind = &bytes[at + 4..at + 8];
        if kind != b"IHDR" {
            return Err(decode_fail("guest PNG does not start with IHDR"));
        }
        let data = &bytes[at + 8..at + 8 + len];
        let width = read_u32(data, 0)?;
        let height = read_u32(data, 4)?;
        let bit_depth = data[8];
        let colour = data[9];
        let interlace = data[12];
        if bit_depth != 8 || interlace != 0 {
            return Err(decode_fail(
                "guest screenshot must be 8-bit and non-interlaced",
            ));
        }
        let channels = match colour {
            0 => 1,
            2 => 3,
            4 => 2,
            6 => 4,
            other => {
                return Err(decode_fail(format!(
                    "guest screenshot colour type {other} is unsupported"
                )))
            }
        };
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(decode_fail(format!(
                "guest screenshot size {width}x{height} is out of range"
            )));
        }
        (width, height, channels)
    };
    let mut idat = Vec::new();
    let mut saw_end = false;
    at += 12 + 13;
    while at < bytes.len() {
        if bytes.len() - at < 12 {
            return Err(decode_fail("truncated guest PNG chunk"));
        }
        let len = read_u32(bytes, at)? as usize;
        if len > bytes.len() - at - 12 {
            return Err(decode_fail("guest PNG chunk overruns the file"));
        }
        let kind = &bytes[at + 4..at + 8];
        if kind == b"IDAT" {
            idat.extend_from_slice(&bytes[at + 8..at + 8 + len]);
        } else if kind == b"IEND" {
            saw_end = true;
        } else if kind == b"IHDR" {
            return Err(decode_fail("duplicate IHDR"));
        }
        at += 12 + len;
        if saw_end {
            break;
        }
    }
    if idat.is_empty() {
        return Err(decode_fail("guest PNG has no IDAT"));
    }
    let row = width as usize * channels as usize;
    let expected = height as usize * (row + 1);
    let mut decoder = flate2::read::ZlibDecoder::new(&idat[..]);
    let mut raw = Vec::new();
    (&mut decoder)
        .take(expected as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|err| decode_fail(format!("guest PNG zlib: {err}")))?;
    if raw.len() != expected {
        return Err(decode_fail(format!(
            "guest PNG decompressed {} bytes, expected {expected}",
            raw.len()
        )));
    }
    let mut pixels = vec![0u8; row * height as usize];
    for y in 0..height as usize {
        let src = &raw[y * (row + 1)..(y + 1) * (row + 1)];
        let filter = src[0];
        let cur = &src[1..];
        let (before, target) = pixels.split_at_mut(y * row);
        let prev: Option<&[u8]> = if y == 0 {
            None
        } else {
            Some(&before[(y - 1) * row..y * row])
        };
        unfilter_row(filter, cur, prev, target, channels as usize, y)?;
    }
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for chunk in pixels.chunks_exact(channels as usize) {
        match channels {
            1 => rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], 255]),
            2 => rgba.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]),
            3 => rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]),
            4 => rgba.extend_from_slice(chunk),
            _ => unreachable!(),
        }
    }
    Ok(Frame {
        width,
        height,
        rgba,
    })
}

fn unfilter_row(
    filter: u8,
    cur: &[u8],
    prev: Option<&[u8]>,
    out: &mut [u8],
    bpp: usize,
    y: usize,
) -> Result<(), O5Error> {
    for i in 0..cur.len() {
        let left = if i >= bpp { out[i - bpp] } else { 0 };
        let up = prev.map_or(0, |p| p[i]);
        let up_left = if i >= bpp {
            prev.map_or(0, |p| p[i - bpp])
        } else {
            0
        };
        let value = match filter {
            0 => cur[i],
            1 => cur[i].wrapping_add(left),
            2 => cur[i].wrapping_add(up),
            3 => cur[i].wrapping_add(((left as u16 + up as u16) / 2) as u8),
            4 => cur[i].wrapping_add(paeth(left, up, up_left)),
            other => {
                return Err(decode_fail(format!(
                    "row {y} has unknown filter {other}"
                )))
            }
        };
        out[i] = value;
    }
    Ok(())
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let pa = (p - a as i16).abs();
    let pb = (p - b as i16).abs();
    let pc = (p - c as i16).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// D1-compatible `rgba` file: text header + pixel bytes.
pub fn encode_rgba_file(width: u32, height: u32, frame_seq: u32, rgba: &[u8]) -> Vec<u8> {
    let header = format!(
        "HAPSIMFRAME 1\nformat=rgba8\nwidth={width}\nheight={height}\nstride={}\nframe={frame_seq}\nENDHDR\n",
        width * 4
    );
    let mut out = Vec::with_capacity(header.len() + rgba.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(rgba);
    out
}

/// D1-compatible PAM file: `P7` header + RGBA pixel bytes.
pub fn encode_pam_file(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let header = format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    );
    let mut out = Vec::with_capacity(header.len() + rgba.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(rgba);
    out
}

/// Read big-endian IHDR width/height from any PNG (a quick size probe; the
/// caller still decodes before trusting pixels).
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(w: u32, h: u32) -> Vec<u8> {
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                px.push((x * 7 + y * 13) as u8);
                px.push((x + y * 3) as u8);
                px.push((x ^ y) as u8);
                px.push(255);
            }
        }
        px
    }

    #[test]
    fn d1_round_trip_is_byte_stable() {
        let px = sample(37, 21);
        let png = encode_d1_png(37, 21, &px).unwrap();
        let mut budget = 256 * 1024 * 1024;
        let frame = decode_d1_png(&png, &mut budget).unwrap();
        assert_eq!((frame.width, frame.height), (37, 21));
        assert_eq!(frame.rgba, px);
        // Re-encoding the decoded pixels reproduces the same bytes.
        assert_eq!(encode_d1_png(37, 21, &frame.rgba).unwrap(), png);
        // The total-decode allowance is judged before inflating.
        let mut exhausted = 1usize;
        let err = decode_d1_png(&png, &mut exhausted).unwrap_err();
        assert_eq!(err.reason, FRAME_DECODE_FAILED);
        assert!(err.detail.contains("total decoded budget"), "{}", err.detail);
    }

    #[test]
    fn d1_encoder_matches_the_c_stored_deflate_shape() {
        let png = encode_d1_png(2, 2, &sample(2, 2)).unwrap();
        // 8 sig + IHDR 25 + IDAT (12 + 2 + 2*(5+65535? no, one block) ) + IEND 12.
        // Raw is 2 rows of (1 + 8) bytes = 18; stored block is 5 + 18; zlib adds 6.
        assert_eq!(&png[..8], &SIGNATURE);
        assert_eq!(&png[12..16], b"IHDR");
        assert!(png.len() < 200);
        // zlib CMF/FLG at the start of IDAT (offset 8+25+8).
        assert_eq!(png[8 + 25 + 8], 0x78);
        assert_eq!(png[8 + 25 + 9], 0x01);
    }

    #[test]
    fn d1_decoder_rejects_extra_chunks_and_bad_filters() {
        let px = sample(4, 3);
        let mut png = encode_d1_png(4, 3, &px).unwrap();
        // Insert an ancillary chunk after IHDR (offset 33).
        let mut bad = png[..33].to_vec();
        bad.extend_from_slice(&[0, 0, 0, 1]);
        bad.extend_from_slice(b"tEXt");
        bad.push(b'x');
        bad.extend_from_slice(&crc32(b"tEXt\x78").to_be_bytes());
        bad.extend_from_slice(&png[33..]);
        let mut budget = 256 * 1024 * 1024;
        let err = decode_d1_png(&bad, &mut budget).unwrap_err();
        assert_eq!(err.reason, FRAME_DECODE_FAILED);
        // Corrupt the row filter byte (first byte of the stored block).
        png[8 + 25 + 10 + 5] = 1;
        let err = decode_d1_png(&png, &mut budget).unwrap_err();
        assert_eq!(err.reason, FRAME_DECODE_FAILED);
    }

    #[test]
    fn d1_decoder_rejects_oversized_declared_dimensions() {
        let px = sample(3, 3);
        let mut png = encode_d1_png(3, 3, &px).unwrap();
        png[16..20].copy_from_slice(&5000u32.to_be_bytes());
        // Keep the IHDR CRC valid so the test reaches the dimension check.
        let crc = crc32(&png[12..29]);
        png[29..33].copy_from_slice(&crc.to_be_bytes());
        let mut budget = 256 * 1024 * 1024;
        let err = decode_d1_png(&png, &mut budget).unwrap_err();
        assert_eq!(err.reason, FRAME_SIZE_INVALID);
    }

    #[test]
    fn guest_decoder_handles_every_filter() {
        // Build raw rows with Sub/Up/Average/Paeth from a known image.
        let (w, h) = (5u32, 5u32);
        let px = sample(w, h);
        for filter in 0..=4u8 {
            let png = encode_guest_with_filter(w, h, &px, filter);
            let frame = decode_guest_png(&png).unwrap();
            assert_eq!(frame.rgba, px, "filter {filter}");
        }
    }

    #[test]
    fn guest_decoder_accepts_rgb() {
        let (w, h) = (4u32, 3u32);
        let rgba = sample(w, h);
        let rgb: Vec<u8> = rgba
            .chunks_exact(4)
            .flat_map(|c| [c[0], c[1], c[2]])
            .collect();
        let png = guest_png(w, h, 2, &rgb, 0);
        let frame = decode_guest_png(&png).unwrap();
        assert_eq!(frame.rgba, rgba);
    }

    fn encode_guest_with_filter(w: u32, h: u32, rgba: &[u8], filter: u8) -> Vec<u8> {
        let mut rgb = Vec::new();
        for c in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&c[..3]);
        }
        guest_png(w, h, 2, &rgb, filter)
    }

    /// Minimal general PNG builder for tests: colour type 2, 8-bit, one IDAT
    /// compressed with flate2 (not the stored-deflate D1 profile).
    fn guest_png(w: u32, h: u32, colour: u8, pixels: &[u8], filter: u8) -> Vec<u8> {
        let channels = if colour == 6 { 4 } else { 3 };
        let row = w as usize * channels;
        let mut raw = Vec::new();
        for y in 0..h as usize {
            raw.push(filter);
            let cur = &pixels[y * row..(y + 1) * row];
            let prev = if y == 0 {
                vec![0u8; row]
            } else {
                pixels[(y - 1) * row..y * row].to_vec()
            };
            for i in 0..row {
                let left = if i >= channels { cur[i - channels] } else { 0 };
                let up = prev[i];
                let up_left = if i >= channels { prev[i - channels] } else { 0 };
                let out = match filter {
                    0 => cur[i],
                    1 => cur[i].wrapping_sub(left),
                    2 => cur[i].wrapping_sub(up),
                    3 => cur[i].wrapping_sub(((left as u16 + up as u16) / 2) as u8),
                    4 => cur[i].wrapping_sub(paeth(left, up, up_left)),
                    _ => panic!(),
                };
                raw.push(out);
            }
        }
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
        std::io::Write::write_all(&mut enc, &raw).unwrap();
        let idat = enc.finish().unwrap();
        let mut out = SIGNATURE.to_vec();
        let mut ihdr = [0u8; 13];
        ihdr[0..4].copy_from_slice(&w.to_be_bytes());
        ihdr[4..8].copy_from_slice(&h.to_be_bytes());
        ihdr[8] = 8;
        ihdr[9] = colour;
        write_chunk(&mut out, b"IHDR", &ihdr);
        write_chunk(&mut out, b"IDAT", &idat);
        write_chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn encoded_png_fits_the_d1_file_cap_at_the_pixel_limit() {
        // 1024x512 stores to ~2.1 MB of deflate payload, so the encoder must
        // refuse it on the *file* cap even though the pixel count is legal.
        let px = vec![0u8; 1024 * 512 * 4];
        let err = encode_d1_png(1024, 512, &px).unwrap_err();
        assert_eq!(err.reason, FRAME_SIZE_INVALID);
    }
}
