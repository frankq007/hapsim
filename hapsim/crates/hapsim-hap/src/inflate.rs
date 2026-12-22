//! Minimal DEFLATE (RFC 1951) decoder.
//!
//! P4-A must read the two metadata entries of a HAP without a third-party
//! dependency, so this is a self-contained inflate.  It is deliberately
//! defensive: every read is bounds-checked, the output is capped by the
//! caller (never grow past the declared uncompressed size), and malformed
//! streams return [`InflateError`] instead of panicking.  Only raw DEFLATE
//! (no zlib/gzip wrapper) is accepted, which is what a ZIP entry carries.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InflateError {
    /// The stream ended before the final block or a required byte.
    Truncated,
    /// A structural or Huffman coding error.
    Invalid(&'static str),
    /// Producing the next byte would exceed the caller's output cap.
    TooLarge,
}

impl fmt::Display for InflateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InflateError::Truncated => write!(f, "truncated deflate stream"),
            InflateError::Invalid(detail) => write!(f, "invalid deflate stream: {detail}"),
            InflateError::TooLarge => write!(f, "deflate output exceeds the declared/limit size"),
        }
    }
}

/// Inflate a raw DEFLATE stream, refusing to produce more than `limit` bytes.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let mut reader = Bits {
        data,
        pos: 0,
        buf: 0,
        cnt: 0,
    };
    let mut out = Vec::new();
    loop {
        let last = reader.bits(1)? == 1;
        match reader.bits(2)? {
            0 => stored(&mut reader, &mut out, limit)?,
            1 => {
                let (lit, dist) = fixed_trees();
                compressed(&mut reader, &mut out, limit, &lit, &dist)?;
            }
            2 => {
                let (lit, dist) = dynamic_trees(&mut reader)?;
                compressed(&mut reader, &mut out, limit, &lit, &dist)?;
            }
            _ => return Err(InflateError::Invalid("reserved block type")),
        }
        if last {
            break;
        }
    }
    Ok(out)
}

fn push(out: &mut Vec<u8>, byte: u8, limit: usize) -> Result<(), InflateError> {
    if out.len() >= limit {
        return Err(InflateError::TooLarge);
    }
    out.push(byte);
    Ok(())
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u32,
}

impl Bits<'_> {
    /// Read `n` (0..=16) bits, least-significant bit first.
    fn bits(&mut self, n: u32) -> Result<u32, InflateError> {
        debug_assert!(n <= 16);
        while self.cnt < n {
            let byte = *self.data.get(self.pos).ok_or(InflateError::Truncated)?;
            self.pos += 1;
            self.buf |= (byte as u32) << self.cnt;
            self.cnt += 8;
        }
        let mask = if n == 0 { 0 } else { (1u32 << n) - 1 };
        let value = self.buf & mask;
        self.buf >>= n;
        self.cnt -= n;
        Ok(value)
    }

    /// Discard buffered bits up to the next byte boundary.  `pos` already
    /// points past every byte that was buffered, so this only drops bits.
    fn align(&mut self) {
        self.buf = 0;
        self.cnt = 0;
    }

    fn take(&mut self, n: usize) -> Result<&[u8], InflateError> {
        self.align();
        let end = self.pos.checked_add(n).ok_or(InflateError::Truncated)?;
        let slice = self.data.get(self.pos..end).ok_or(InflateError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }
}

fn stored(reader: &mut Bits, out: &mut Vec<u8>, limit: usize) -> Result<(), InflateError> {
    reader.align();
    let header = reader.take(4)?;
    let len = u16::from_le_bytes([header[0], header[1]]) as usize;
    let nlen = u16::from_le_bytes([header[2], header[3]]);
    if (len as u16) != !nlen {
        return Err(InflateError::Invalid("stored block NLEN mismatch"));
    }
    if out.len().saturating_add(len) > limit {
        return Err(InflateError::TooLarge);
    }
    out.extend_from_slice(reader.take(len)?);
    Ok(())
}

struct Huffman {
    /// `counts[n]` is the number of codes of length `n`.
    counts: [u16; 16],
    /// Symbols ordered by (code length, symbol).
    symbols: Vec<u16>,
}

impl Huffman {
    fn build(lengths: &[u8]) -> Result<Huffman, InflateError> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len > 15 {
                return Err(InflateError::Invalid("code length exceeds 15"));
            }
            counts[len as usize] += 1;
        }
        // Length 0 means "symbol absent"; it must not participate in the
        // canonical code space check.
        counts[0] = 0;
        let mut left: i32 = 1;
        for len in 1..=15 {
            left <<= 1;
            left -= counts[len] as i32;
            if left < 0 {
                return Err(InflateError::Invalid("over-subscribed Huffman code"));
            }
        }
        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let slot = offsets[len as usize] as usize;
                if slot >= symbols.len() {
                    return Err(InflateError::Invalid("Huffman symbol overflow"));
                }
                symbols[slot] = symbol as u16;
                offsets[len as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, reader: &mut Bits) -> Result<u16, InflateError> {
        let mut code: u32 = 0;
        let mut first: u32 = 0;
        let mut index: usize = 0;
        for len in 1..=15 {
            code |= reader.bits(1)?;
            let count = self.counts[len] as u32;
            if code < first + count {
                let slot = index + (code - first) as usize;
                return self
                    .symbols
                    .get(slot)
                    .copied()
                    .ok_or(InflateError::Invalid("Huffman code out of range"));
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::Invalid("invalid Huffman code"))
    }
}

fn fixed_trees() -> (Huffman, Huffman) {
    let mut lit_lengths = [0u8; 288];
    for (symbol, len) in lit_lengths.iter_mut().enumerate() {
        *len = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let dist_lengths = [5u8; 32];
    (
        Huffman::build(&lit_lengths).expect("fixed literal tree is valid"),
        Huffman::build(&dist_lengths).expect("fixed distance tree is valid"),
    )
}

fn dynamic_trees(reader: &mut Bits) -> Result<(Huffman, Huffman), InflateError> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = reader.bits(5)? as usize + 257;
    let hdist = reader.bits(5)? as usize + 1;
    let hclen = reader.bits(4)? as usize + 4;
    let mut cl_lengths = [0u8; 19];
    for &index in ORDER.iter().take(hclen) {
        cl_lengths[index] = reader.bits(3)? as u8;
    }
    let cl_tree = Huffman::build(&cl_lengths)?;

    let total = hlit + hdist;
    let mut lengths = vec![0u8; total];
    let mut i = 0;
    while i < total {
        let symbol = cl_tree.decode(reader)?;
        match symbol {
            0..=15 => {
                lengths[i] = symbol as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err(InflateError::Invalid("repeat code with no previous length"));
                }
                let repeat = 3 + reader.bits(2)? as usize;
                let previous = lengths[i - 1];
                if i + repeat > total {
                    return Err(InflateError::Invalid("code length repeat overruns the table"));
                }
                for slot in &mut lengths[i..i + repeat] {
                    *slot = previous;
                }
                i += repeat;
            }
            17 => {
                let repeat = 3 + reader.bits(3)? as usize;
                if i + repeat > total {
                    return Err(InflateError::Invalid("zero repeat overruns the table"));
                }
                i += repeat;
            }
            18 => {
                let repeat = 11 + reader.bits(7)? as usize;
                if i + repeat > total {
                    return Err(InflateError::Invalid("long zero repeat overruns the table"));
                }
                i += repeat;
            }
            _ => return Err(InflateError::Invalid("invalid code length symbol")),
        }
    }
    Ok((
        Huffman::build(&lengths[..hlit])?,
        Huffman::build(&lengths[hlit..])?,
    ))
}

const LENGTH_BASE: [(u16, u32); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

const DIST_BASE: [(u16, u32); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (16385, 13),
    (24577, 13),
];

fn compressed(
    reader: &mut Bits,
    out: &mut Vec<u8>,
    limit: usize,
    lit: &Huffman,
    dist: &Huffman,
) -> Result<(), InflateError> {
    loop {
        let symbol = lit.decode(reader)?;
        match symbol {
            0..=255 => push(out, symbol as u8, limit)?,
            256 => return Ok(()),
            257..=285 => {
                let (base, extra) = LENGTH_BASE[(symbol - 257) as usize];
                let length = base as usize + reader.bits(extra)? as usize;
                let dsymbol = dist.decode(reader)? as usize;
                let (dbase, dextra) = *DIST_BASE
                    .get(dsymbol)
                    .ok_or(InflateError::Invalid("reserved distance symbol"))?;
                let distance = dbase as usize + reader.bits(dextra)? as usize;
                if distance == 0 || distance > out.len() {
                    return Err(InflateError::Invalid("distance reaches before the output"));
                }
                for _ in 0..length {
                    let byte = out[out.len() - distance];
                    push(out, byte, limit)?;
                }
            }
            _ => return Err(InflateError::Invalid("reserved literal/length symbol")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .map(|b| (b as char).to_digit(16).expect("hex digit") as u8)
            .collect();
        assert_eq!(digits.len() % 2, 0);
        digits.chunks(2).map(|pair| (pair[0] << 4) | pair[1]).collect()
    }

    #[test]
    fn decodes_a_fixed_huffman_block() {
        // zlib -15 of "hello hello hello hello" (fixed block).
        let stream = hex("cb48cdc9c957c8402701");
        let out = inflate(&stream, 1024).unwrap();
        assert_eq!(out, b"hello hello hello hello");
    }

    #[test]
    fn decodes_a_dynamic_huffman_block() {
        // zlib -15 of 2419 bytes of six repeated words; this one uses a
        // dynamic tree with length/distance matches.
        let stream = hex(
            "7d56dbaec2300cfb95fdda22aa813460123ce5eb81955127b179a9cedadc1c3be12cf3f53a4fd69ef3746aebfbf4cf9ff3ba9d8fb36d8fcb7abf7dbf96dd3ede1d5f965d7bc47ef61b3039bcf039c6dd8dfd77f0a42c0cc9b25ff5e2bba5e99011e39e9b44acefdd2f5a7913e04261d0fa88072b662fcba06f748b141b2161041ff919b78c2b000bd52301aedb85757b2b591954ac041b32a48116e31692043a047ccf1ca21d914b511c580e1eb039c503af6383e0393efc436089fdf14dc511c303046c822c84136b655c43eb336552f8aa6de02026de523ff4de620a273c6b57ab755b525f7446f5aa4589672102245e46085a4350842bc5155b1a4ef392486450b8466a8996c6c5a370e5de529b41e12b8d127ae74a9293c9f642e6a82cc68c1412897de47c9fe4f069eaa5542b0de4fd0fa9a6372ff90d34bda68a86e830b2792a63cec781e3a3592852244c8d5696b0fe07e005",
        );
        let out = inflate(&stream, 8192).unwrap();
        assert_eq!(out.len(), 2419);
        assert!(out.starts_with(b"gamma beta delta zeta alpha alpha epsilon alpha gamma epsilon alpha epsilon beta"));
    }

    #[test]
    fn decodes_a_stored_block() {
        // BFINAL=1, BTYPE=00, pad to byte, LEN=3, NLEN=!3, "abc".
        let mut stream = vec![0x01];
        stream.extend_from_slice(&3u16.to_le_bytes());
        stream.extend_from_slice(&(!3u16).to_le_bytes());
        stream.extend_from_slice(b"abc");
        assert_eq!(inflate(&stream, 16).unwrap(), b"abc");
    }

    #[test]
    fn rejects_a_truncated_stream() {
        let stream = hex("cb48cdc9c957c8402701");
        for cut in 1..stream.len() {
            assert!(
                inflate(&stream[..cut], 1024).is_err(),
                "a {cut}-byte prefix must not decode"
            );
        }
    }

    #[test]
    fn rejects_a_corrupt_huffman_header() {
        // BFINAL=1, BTYPE=10 (dynamic), HLIT=257, HDIST=1, HCLEN=4, then four
        // code-length codes each of width 1: over-subscribed.
        let mut writer = BitWriter::default();
        writer.put(1, 1);
        writer.put(2, 2);
        writer.put(0, 5);
        writer.put(0, 5);
        writer.put(0, 4);
        for _ in 0..4 {
            writer.put(1, 3);
        }
        let err = inflate(&writer.finish(), 1024).unwrap_err();
        assert_eq!(err, InflateError::Invalid("over-subscribed Huffman code"));
    }

    #[test]
    fn rejects_a_stored_block_with_bad_nlen() {
        let mut stream = vec![0x01];
        stream.extend_from_slice(&3u16.to_le_bytes());
        stream.extend_from_slice(&0u16.to_le_bytes());
        stream.extend_from_slice(b"abc");
        assert!(inflate(&stream, 16).is_err());
    }

    #[test]
    fn caps_output_at_the_limit() {
        // 200 NUL bytes compress to a 6-byte fixed block; a 100-byte cap must
        // stop before the declared size, not allocate 200 bytes.
        let stream = hex("6360181e0000");
        assert_eq!(inflate(&stream, 200).unwrap().len(), 200);
        assert_eq!(inflate(&stream, 100), Err(InflateError::TooLarge));
        assert_eq!(inflate(&stream, 0), Err(InflateError::TooLarge));
    }

    #[test]
    fn rejects_a_distance_before_the_output() {
        // Fixed block: literal 'A', then length 3 (code 257), distance 3
        // (code 2), which reaches before the start of the output.
        let mut writer = BitWriter::default();
        writer.put(1, 1); // BFINAL
        writer.put(1, 2); // BTYPE=01 (fixed)
        writer.put_huffman(0x30 + 65, 8); // literal 'A'
        writer.put_huffman(257 - 256, 7); // length code 257
        writer.put_huffman(2, 5); // distance code 2 (base 3)
        writer.put_huffman(0, 7); // end of block (256)
        let err = inflate(&writer.finish(), 1024).unwrap_err();
        assert_eq!(err, InflateError::Invalid("distance reaches before the output"));
    }

    #[test]
    fn rejects_reserved_block_type() {
        let mut writer = BitWriter::default();
        writer.put(1, 1);
        writer.put(3, 2);
        assert_eq!(
            inflate(&writer.finish(), 16),
            Err(InflateError::Invalid("reserved block type"))
        );
    }

    /// Test-only bit writer: values are written least-significant bit first;
    /// Huffman codes are written most-significant bit first.
    #[derive(Default)]
    struct BitWriter {
        bytes: Vec<u8>,
        count: u32,
    }

    impl BitWriter {
        fn put(&mut self, value: u32, bits: u32) {
            for i in 0..bits {
                self.bit((value >> i) & 1 == 1);
            }
        }

        fn put_huffman(&mut self, code: u32, bits: u32) {
            for i in (0..bits).rev() {
                self.bit((code >> i) & 1 == 1);
            }
        }

        fn bit(&mut self, one: bool) {
            if self.count % 8 == 0 {
                self.bytes.push(0);
            }
            if one {
                let last = self.bytes.len() - 1;
                self.bytes[last] |= 1 << (self.count % 8);
            }
            self.count += 1;
        }

        fn finish(self) -> Vec<u8> {
            self.bytes
        }
    }
}
