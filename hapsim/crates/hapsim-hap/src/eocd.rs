//! Minimal end-of-central-directory pre-scan for limits the `zip` crate does
//! not expose.
//!
//! The `zip` crate owns central-directory parsing.  It does not report the
//! declared central-directory size, the on-disk entry count before parsing,
//! or whether the archive is multi-disk, and it accepts ZIP64.  This module
//! reads the fixed EOCD record (and the ZIP64 locator signature just before
//! it) before the crate is constructed, then walks the central-directory
//! headers to count real entries and prove they match the EOCD declaration.
//!
//! The walk starts from the crate's own central-directory position
//! ([`zip::ZipArchive::central_directory_start`]) and ends at the real EOCD
//! record, not at `cd_offset + cd_size`: both of those fields come from the
//! same unverified EOCD, so an archive that shrinks `cd_size` to hide trailing
//! records would otherwise pass.  The crate rebases a relative `cd_offset` by
//! the archive offset (prepended bytes), so a prefixed archive is walked where
//! it really starts.
//!
//! Problems map to the preflight reason tokens via [`Problem`]:
//! `NotZip` → `hap-not-zip`, `Unsupported` → `hap-zip-unsupported`,
//! `TooLarge` → `hap-entry-too-large`, `Invalid` → `hap-zip-invalid`,
//! `Comment` → `hap-zip-comment`.

use crate::{MAX_CENTRAL_DIR_BYTES, MAX_ENTRIES};

pub(crate) const SIG_EOCD: u32 = 0x0605_4b50;
pub(crate) const SIG_CENTRAL: u32 = 0x0201_4b50;
pub(crate) const SIG_ZIP64_LOCATOR: u32 = 0x0706_4b50;
/// Optional record that may follow the last central-directory header.
pub(crate) const SIG_DIGITAL_SIGNATURE: u32 = 0x0505_4b50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    NotZip,
    Unsupported,
    Invalid,
    TooLarge,
    /// The EOCD record carries a non-empty archive comment.  The device
    /// refuses any non-empty EOCD comment, and preflight predicts
    /// installability, so hapsim aligns with the device.
    Comment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScanError {
    pub problem: Problem,
    pub detail: String,
}

impl ScanError {
    fn new(problem: Problem, detail: impl Into<String>) -> Self {
        ScanError {
            problem,
            detail: detail.into(),
        }
    }
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, ScanError> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| ScanError::new(Problem::Invalid, "truncated 16-bit field"))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, ScanError> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| ScanError::new(Problem::Invalid, "truncated 32-bit field"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Find the end-of-central-directory record.  The record (including its
/// comment) must end exactly at the end of the file; trailing bytes are
/// refused.
fn find_eocd(data: &[u8]) -> Result<usize, ScanError> {
    if data.len() < 22 {
        return Err(ScanError::new(
            Problem::NotZip,
            "file is shorter than an EOCD record",
        ));
    }
    let first = data.len().saturating_sub(22 + 0xFFFF);
    for pos in (first..=data.len() - 22).rev() {
        if read_u32(data, pos).ok() != Some(SIG_EOCD) {
            continue;
        }
        let comment_len = read_u16(data, pos + 20)? as usize;
        if pos + 22 + comment_len == data.len() {
            return Ok(pos);
        }
    }
    Err(ScanError::new(
        Problem::NotZip,
        "no end-of-central-directory record at the end of the file",
    ))
}

/// Limits that must be checked before the `zip` crate is constructed.
///
/// The crate accepts ZIP64 and multi-disk archives and parses the central
/// directory from the unverified EOCD fields, so these rejections cannot wait
/// for it.  `eocd` is the absolute position of the EOCD record; the walk later
/// stops there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanLimits {
    pub eocd: usize,
    pub declared_entries: usize,
}

/// Validate the EOCD fields the `zip` crate does not expose.
pub(crate) fn scan_limits(data: &[u8]) -> Result<ScanLimits, ScanError> {
    let eocd = find_eocd(data)?;
    // The device refuses any non-empty EOCD comment (benign and forged
    // comments get the same device error), so a bare-preflight accept would
    // mispredict installability.  The comment is never echoed, so this is not
    // an injection defense; it is installability alignment.
    if read_u16(data, eocd + 20)? != 0 {
        return Err(ScanError::new(
            Problem::Comment,
            "EOCD record carries a non-empty archive comment",
        ));
    }
    let disk = read_u16(data, eocd + 4)?;
    let central_disk = read_u16(data, eocd + 6)?;
    let entries_disk = read_u16(data, eocd + 8)?;
    let entries_total = read_u16(data, eocd + 10)?;
    let cd_size = read_u32(data, eocd + 12)?;
    let cd_offset = read_u32(data, eocd + 16)?;

    // The ZIP64 locator sits immediately before the EOCD record.
    if eocd >= 20 && read_u32(data, eocd - 20).ok() == Some(SIG_ZIP64_LOCATOR) {
        return Err(ScanError::new(
            Problem::Unsupported,
            "ZIP64 archives are not supported",
        ));
    }
    if disk != 0 || central_disk != 0 || entries_disk != entries_total {
        return Err(ScanError::new(
            Problem::Unsupported,
            "multi-disk archives are not supported",
        ));
    }
    if entries_total == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        return Err(ScanError::new(
            Problem::Unsupported,
            "ZIP64 archives are not supported",
        ));
    }
    let count = entries_total as usize;
    if count > MAX_ENTRIES {
        return Err(ScanError::new(
            Problem::TooLarge,
            format!("{count} entries exceed the {MAX_ENTRIES}-entry limit"),
        ));
    }
    if cd_size as u64 > MAX_CENTRAL_DIR_BYTES {
        return Err(ScanError::new(
            Problem::TooLarge,
            format!(
                "central directory is {cd_size} bytes, over the {MAX_CENTRAL_DIR_BYTES}-byte limit"
            ),
        ));
    }
    // Boundary sanity only: the declared directory must lie inside the file
    // and before the EOCD.  This is not the walk bound (see
    // `walk_central_directory`).  `find_eocd` guarantees `eocd < data.len()`,
    // so the `cd_end > eocd` arm already excludes out-of-file directories;
    // the `data.len()` arm is kept as fail-closed defense.
    let cd_end = (cd_offset as usize)
        .checked_add(cd_size as usize)
        .ok_or_else(|| ScanError::new(Problem::Invalid, "central directory offset overflow"))?;
    if cd_end > data.len() || cd_end > eocd {
        return Err(ScanError::new(
            Problem::Invalid,
            "central directory extends past the EOCD record",
        ));
    }
    Ok(ScanLimits {
        eocd,
        declared_entries: count,
    })
}

/// Walk every central-directory header from `start` to the real EOCD record.
///
/// `start` is [`zip::ZipArchive::central_directory_start`], i.e. the EOCD's
/// relative `cd_offset` already rebased by the crate's archive offset.  The
/// walk must land exactly on the EOCD, and the real count must equal the
/// declared count in both directions.  Never use `count * 46 == cd_size`:
/// extra/comment fields make that false for legitimate archives.
///
/// The 4 MiB limit is applied to the span actually walked (`eocd - start`),
/// not to the EOCD's declared `cd_size`: the declaration is unverified and an
/// archive can under-report it while still carrying a directory that the
/// crate parses and this walk examines.
///
/// A single central-directory digital-signature record (`0x05054b50` + u16
/// length) may follow the last header; it is accepted only when it ends
/// exactly at the EOCD.  Any other trailing bytes are refused.
pub(crate) fn walk_central_directory(
    data: &[u8],
    start: u64,
    eocd: usize,
    declared: usize,
) -> Result<usize, ScanError> {
    let start = usize::try_from(start).map_err(|_| {
        ScanError::new(Problem::Invalid, "central directory start offset is too large")
    })?;
    if eocd > data.len() {
        return Err(ScanError::new(
            Problem::Invalid,
            "EOCD position is past the end of the file",
        ));
    }
    if start > eocd {
        return Err(ScanError::new(
            Problem::Invalid,
            "central directory starts after the EOCD record",
        ));
    }
    // Resource limit on what is actually walked.  This must stay after the
    // `start > eocd` check: the subtraction is only safe once start <= eocd.
    let span = eocd - start;
    if span > MAX_CENTRAL_DIR_BYTES as usize {
        return Err(ScanError::new(
            Problem::TooLarge,
            format!(
                "central directory spans {span} bytes from offset {start} to the EOCD at {eocd}, over the {MAX_CENTRAL_DIR_BYTES}-byte limit"
            ),
        ));
    }
    let mut real = 0usize;
    let mut pos = start;
    while pos < eocd {
        if read_u32(data, pos).ok() == Some(SIG_DIGITAL_SIGNATURE) {
            // A signature that runs past the EOCD also fails `end != eocd`
            // below, so no separate `fixed end > eocd` branch is needed.
            let len = read_u16(data, pos + 4)? as usize;
            let end = pos
                .checked_add(6)
                .and_then(|end| end.checked_add(len))
                .ok_or_else(|| {
                    ScanError::new(Problem::Invalid, "digital signature length overflow")
                })?;
            if end != eocd {
                return Err(ScanError::new(
                    Problem::Invalid,
                    "central directory digital signature does not end at the EOCD record",
                ));
            }
            break;
        }
        pos = central_entry_end(data, pos, eocd)?;
        real += 1;
    }
    if real != declared {
        return Err(ScanError::new(
            Problem::Invalid,
            format!("EOCD declares {declared} entries but the central directory contains {real}"),
        ));
    }
    Ok(real)
}

/// Validate one central-directory header at `pos` and return the offset just
/// past its name/extra/comment fields.  `end` bounds the record (the real EOCD
/// position) and is the overrun limit.
fn central_entry_end(data: &[u8], pos: usize, end: usize) -> Result<usize, ScanError> {
    let fixed_end = pos
        .checked_add(46)
        .ok_or_else(|| ScanError::new(Problem::Invalid, "central directory entry offset overflow"))?;
    if fixed_end > end {
        return Err(ScanError::new(
            Problem::Invalid,
            "truncated central directory entry",
        ));
    }
    if read_u32(data, pos)? != SIG_CENTRAL {
        return Err(ScanError::new(
            Problem::Invalid,
            format!("bad central directory entry signature at offset {pos}"),
        ));
    }
    let name_len = read_u16(data, pos + 28)? as usize;
    let extra_len = read_u16(data, pos + 30)? as usize;
    let comment_len = read_u16(data, pos + 32)? as usize;
    let record_end = fixed_end
        .checked_add(name_len)
        .and_then(|end| end.checked_add(extra_len))
        .and_then(|end| end.checked_add(comment_len))
        .ok_or_else(|| ScanError::new(Problem::Invalid, "central directory entry length overflow"))?;
    if record_end > end {
        return Err(ScanError::new(
            Problem::Invalid,
            "central directory entry overruns its record",
        ));
    }
    Ok(record_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eocd(
        disk: u16,
        central_disk: u16,
        entries_disk: u16,
        entries_total: u16,
        cd_size: u32,
        cd_offset: u32,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&disk.to_le_bytes());
        out.extend_from_slice(&central_disk.to_le_bytes());
        out.extend_from_slice(&entries_disk.to_le_bytes());
        out.extend_from_slice(&entries_total.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn central_record(name: &str) -> Vec<u8> {
        let mut out = vec![0u8; 46];
        out[0..4].copy_from_slice(&SIG_CENTRAL.to_le_bytes());
        out[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out
    }

    /// Central directory at offset 0 followed by an EOCD that declares
    /// `declared` entries and (unless overridden) the real directory size.
    fn archive(names: &[&str], declared: u16) -> Vec<u8> {
        let cd = records(names);
        let cd_size = cd.len() as u32;
        finish(cd, declared, cd_size)
    }

    fn records(names: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        for name in names {
            data.extend_from_slice(&central_record(name));
        }
        data
    }

    fn finish(mut cd: Vec<u8>, declared: u16, cd_size: u32) -> Vec<u8> {
        let cd_offset = 0u32;
        cd.extend_from_slice(&eocd(0, 0, declared, declared, cd_size, cd_offset));
        cd
    }

    /// Scan the limits and walk from the directory start (`cd_offset = 0`).
    fn scan(data: &[u8]) -> Result<usize, ScanError> {
        let limits = scan_limits(data)?;
        walk_central_directory(data, 0, limits.eocd, limits.declared_entries)
    }

    #[test]
    fn accepts_a_minimal_empty_archive() {
        let limits = scan_limits(&eocd(0, 0, 0, 0, 0, 0)).unwrap();
        assert_eq!(limits.declared_entries, 0);
        assert_eq!(
            walk_central_directory(&eocd(0, 0, 0, 0, 0, 0), 0, limits.eocd, 0).unwrap(),
            0
        );
    }

    #[test]
    fn rejects_a_one_byte_archive_comment() {
        // The smallest non-empty comment.  Paired with the three-byte case
        // below so `!= 0` and the length boundary are both covered: a check
        // loosened to `> 1` still refuses 3 bytes and would pass that test.
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        let len = data.len();
        data[len - 2..].copy_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(b"X");
        let err = scan_limits(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Comment);
        assert!(err.detail.contains("comment"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_nonempty_archive_comment() {
        // The device refuses any non-empty EOCD comment, so preflight must
        // too: this is the benign control, not a malformed archive.
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        let len = data.len();
        data[len - 2..].copy_from_slice(&3u16.to_le_bytes());
        data.extend_from_slice(b"abc");
        let err = scan_limits(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Comment);
        assert!(err.detail.contains("comment"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_missing_eocd_signature() {
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        data[0] ^= 0xFF;
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::NotZip);
    }

    #[test]
    fn rejects_trailing_bytes() {
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        data.push(0);
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::NotZip);
    }

    #[test]
    fn rejects_a_zip64_locator() {
        let mut data = Vec::new();
        data.extend_from_slice(&SIG_ZIP64_LOCATOR.to_le_bytes());
        data.extend_from_slice(&[0; 16]);
        data.extend_from_slice(&eocd(0, 0, 0, 0, 0, 0));
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::Unsupported);
    }

    #[test]
    fn rejects_zip64_sentinels() {
        for data in [
            eocd(0, 0, 0xFFFF, 0xFFFF, 0, 0),
            eocd(0, 0, 0, 1, 0xFFFF_FFFF, 0),
            eocd(0, 0, 0, 1, 0, 0xFFFF_FFFF),
        ] {
            assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::Unsupported);
        }
    }

    #[test]
    fn rejects_multi_disk_archives() {
        for data in [
            eocd(1, 0, 1, 1, 0, 0),
            eocd(0, 1, 1, 1, 0, 0),
            eocd(0, 0, 1, 2, 0, 0),
        ] {
            assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::Unsupported);
        }
    }

    #[test]
    fn rejects_too_many_entries() {
        let data = eocd(0, 0, 4097, 4097, 0, 0);
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::TooLarge);
    }

    #[test]
    fn rejects_an_oversize_central_directory() {
        let mut data = vec![0; 16];
        let cd_offset = data.len() as u32;
        data.extend_from_slice(&eocd(0, 0, 0, 0, 4 * 1024 * 1024 + 1, cd_offset));
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::TooLarge);
    }

    #[test]
    fn rejects_a_central_directory_that_overruns_the_file() {
        // The EOCD is the whole file; the declared directory starts past it.
        let data = eocd(0, 0, 1, 1, 46, 22);
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::Invalid);
    }

    #[test]
    fn rejects_a_declared_directory_that_extends_past_the_eocd() {
        // The declared directory ends inside the file but past the EOCD.
        let mut data = vec![0; 10];
        let cd_offset = data.len() as u32;
        data.extend_from_slice(&eocd(0, 0, 1, 1, 10, cd_offset));
        let err = scan_limits(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(
            err.detail.contains("past the EOCD"),
            "{}",
            err.detail
        );
    }

    #[test]
    fn rejects_a_nonempty_central_directory_with_no_entries() {
        let mut data = vec![0; 10];
        let cd_offset = data.len() as u32;
        data.extend_from_slice(&eocd(0, 0, 0, 0, 10, cd_offset));
        assert_eq!(scan_limits(&data).unwrap_err().problem, Problem::Invalid);
    }

    #[test]
    fn rejects_a_walk_that_starts_after_the_eocd() {
        let data = archive(&["a"], 1);
        let eocd = scan_limits(&data).unwrap().eocd;
        let err = walk_central_directory(&data, eocd as u64 + 1, eocd, 1).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("after the EOCD"), "{}", err.detail);
    }

    #[test]
    fn rejects_an_eocd_position_past_the_end_of_the_file() {
        let data = archive(&["a"], 1);
        let eocd = scan_limits(&data).unwrap().eocd;
        let err = walk_central_directory(&data, 0, data.len() + 1, 1).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("past the end"), "{}", err.detail);
        // A start past the real file is caught by the same in-file check even
        // when the declared EOCD itself is in range.
        assert!(walk_central_directory(&data, data.len() as u64 + 1, eocd, 1).is_err());
    }

    #[test]
    fn accepts_matching_declared_and_real_entries() {
        assert_eq!(scan(&archive(&["a", "b"], 2)).unwrap(), 2);
    }

    #[test]
    fn rejects_under_reported_entries() {
        let err = scan(&archive(&["a", "b"], 1)).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("declares 1"), "{}", err.detail);
        assert!(err.detail.contains("contains 2"), "{}", err.detail);
    }

    #[test]
    fn rejects_over_reported_entries() {
        let err = scan(&archive(&["a", "b"], 3)).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("declares 3"), "{}", err.detail);
        assert!(err.detail.contains("contains 2"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_shrunk_cd_size_that_hides_a_record() {
        // N1: the EOCD declares one entry and `cd_size` covers only the first
        // record, but a second record still sits between `cd_offset + cd_size`
        // and the real EOCD.  The walk must end at the EOCD, not at cd_end.
        let cd = records(&["a", "b"]);
        let first_len = central_record("a").len() as u32;
        let data = finish(cd, 1, first_len);
        let err = scan(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("declares 1"), "{}", err.detail);
        assert!(err.detail.contains("contains 2"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_walked_span_over_the_central_directory_limit() {
        // 4096 records of 46 + 1024 bytes = 4,382,720 bytes, just over 4 MiB.
        // The EOCD lies about cd_size (46) so only the walked span can catch
        // it; the entry count itself is at the allowed maximum.
        let record = central_record(&"x".repeat(1024));
        let mut cd = Vec::with_capacity(record.len() * MAX_ENTRIES);
        for _ in 0..MAX_ENTRIES {
            cd.extend_from_slice(&record);
        }
        assert!(cd.len() > MAX_CENTRAL_DIR_BYTES as usize);
        let data = finish(cd, MAX_ENTRIES as u16, 46);
        let limits = scan_limits(&data).unwrap();
        assert_eq!(limits.declared_entries, MAX_ENTRIES);
        let err =
            walk_central_directory(&data, 0, limits.eocd, limits.declared_entries).unwrap_err();
        assert_eq!(err.problem, Problem::TooLarge);
        assert!(
            err.detail.contains(&MAX_CENTRAL_DIR_BYTES.to_string()),
            "{}",
            err.detail
        );
    }

    #[test]
    fn accepts_the_archive_offset_rebasing_of_a_prefixed_archive() {
        // N2: 128 bytes of junk, then a central directory whose EOCD
        // `cd_offset` is relative (0).  The crate reports `dir_start` rebased
        // to 128; the walk must start there, not at the raw cd_offset.
        let mut data = vec![0xAA; 128];
        let cd_start = data.len() as u64;
        data.extend_from_slice(&records(&["a", "b"]));
        let cd_size = (data.len() as u32) - 128;
        data.extend_from_slice(&eocd(0, 0, 2, 2, cd_size, 0));
        let limits = scan_limits(&data).unwrap();
        assert_eq!(limits.declared_entries, 2);
        assert_eq!(
            walk_central_directory(&data, cd_start, limits.eocd, 2).unwrap(),
            2
        );
        // Starting at the raw (unrebased) cd_offset lands in the prefix.
        let err = walk_central_directory(&data, 0, limits.eocd, 2).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("signature"), "{}", err.detail);
    }

    #[test]
    fn accepts_a_digital_signature_record_before_the_eocd() {
        let mut cd = records(&["a", "b"]);
        cd.extend_from_slice(&SIG_DIGITAL_SIGNATURE.to_le_bytes());
        cd.extend_from_slice(&3u16.to_le_bytes());
        cd.extend_from_slice(b"sig");
        let cd_size = cd.len() as u32;
        let data = finish(cd, 2, cd_size);
        assert_eq!(scan(&data).unwrap(), 2);
    }

    #[test]
    fn rejects_a_digital_signature_that_does_not_reach_the_eocd() {
        let mut cd = records(&["a"]);
        cd.extend_from_slice(&SIG_DIGITAL_SIGNATURE.to_le_bytes());
        cd.extend_from_slice(&3u16.to_le_bytes());
        cd.extend_from_slice(b"sig");
        let cd_size = cd.len() as u32;
        let mut data = finish(cd, 1, cd_size);
        // Insert a gap between the signature and the EOCD.
        let eocd_pos = data.len() - 22;
        data.insert(eocd_pos, 0);
        let limits = scan_limits(&data).unwrap();
        let err =
            walk_central_directory(&data, 0, limits.eocd, limits.declared_entries).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("digital signature"), "{}", err.detail);
    }

    #[test]
    fn rejects_other_trailing_bytes_before_the_eocd() {
        let mut cd = records(&["a"]);
        cd.extend_from_slice(&[0; 46]);
        let cd_size = cd.len() as u32;
        let data = finish(cd, 1, cd_size);
        let err = scan(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("signature"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_truncated_central_directory_entry() {
        let mut cd = central_record("a");
        let mut second = central_record("b");
        second.truncate(20);
        cd.extend_from_slice(&second);
        let cd_size = cd.len() as u32;
        let data = finish(cd, 2, cd_size);
        let err = scan(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("truncated"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_record_whose_fields_overrun_the_eocd() {
        // A full 46-byte header is present, but the declared name length runs
        // past the EOCD.  This is the `record_end > end` bound, distinct from
        // the short-header truncation case.
        let mut data = central_record("a");
        let eocd_pos = data.len();
        data.extend_from_slice(&eocd(0, 0, 1, 1, eocd_pos as u32, 0));
        data[28..30].copy_from_slice(&100u16.to_le_bytes());
        let limits = scan_limits(&data).unwrap();
        let err =
            walk_central_directory(&data, 0, limits.eocd, limits.declared_entries).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("overruns"), "{}", err.detail);
    }

    #[test]
    fn rejects_a_bad_central_signature_during_the_walk() {
        let mut data = archive(&["a", "b"], 2);
        data[0] ^= 0xFF;
        let err = scan(&data).unwrap_err();
        assert_eq!(err.problem, Problem::Invalid);
        assert!(err.detail.contains("signature"), "{}", err.detail);
    }
}
