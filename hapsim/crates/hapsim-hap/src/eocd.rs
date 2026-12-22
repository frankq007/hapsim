//! Minimal end-of-central-directory pre-scan for limits the `zip` crate does
//! not expose.
//!
//! The `zip` crate owns central-directory parsing.  It does not report the
//! declared central-directory size, the on-disk entry count before parsing,
//! or whether the archive is multi-disk, and it accepts ZIP64.  This module
//! reads only the fixed EOCD record (and the ZIP64 locator signature just
//! before it) so those limits and rejections still happen before the crate
//! touches the archive.  No entry is parsed here.
//!
//! Problems map to the preflight reason tokens via [`Problem`]:
//! `NotZip` → `hap-not-zip`, `Unsupported` → `hap-zip-unsupported`,
//! `TooLarge` → `hap-entry-too-large`, `Invalid` → `hap-zip-invalid`.

use crate::{MAX_CENTRAL_DIR_BYTES, MAX_ENTRIES};

pub(crate) const SIG_EOCD: u32 = 0x0605_4b50;
pub(crate) const SIG_ZIP64_LOCATOR: u32 = 0x0706_4b50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    NotZip,
    Unsupported,
    Invalid,
    TooLarge,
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

/// Validate the EOCD fields the `zip` crate does not expose and return the
/// declared entry count.
pub(crate) fn scan(data: &[u8]) -> Result<usize, ScanError> {
    let eocd = find_eocd(data)?;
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
    let cd_start = cd_offset as usize;
    let cd_end = cd_start
        .checked_add(cd_size as usize)
        .ok_or_else(|| ScanError::new(Problem::Invalid, "central directory offset overflow"))?;
    if cd_end > data.len() || cd_end > eocd {
        return Err(ScanError::new(
            Problem::Invalid,
            "central directory extends past the EOCD record",
        ));
    }
    if count == 0 && cd_size != 0 {
        return Err(ScanError::new(
            Problem::Invalid,
            "central directory size does not match its entries",
        ));
    }
    // Per-entry bounds and declared sizes are the zip crate's job; the only
    // archive-wide size check available without parsing is the central
    // directory size above.
    Ok(count)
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

    #[test]
    fn accepts_a_minimal_empty_archive() {
        assert_eq!(scan(&eocd(0, 0, 0, 0, 0, 0)).unwrap(), 0);
    }

    #[test]
    fn accepts_an_empty_archive_with_a_comment() {
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        let len = data.len();
        data[len - 2..].copy_from_slice(&3u16.to_le_bytes());
        data.extend_from_slice(b"abc");
        assert_eq!(scan(&data).unwrap(), 0);
    }

    #[test]
    fn rejects_a_missing_eocd_signature() {
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        data[0] ^= 0xFF;
        assert_eq!(scan(&data).unwrap_err().problem, Problem::NotZip);
    }

    #[test]
    fn rejects_trailing_bytes() {
        let mut data = eocd(0, 0, 0, 0, 0, 0);
        data.push(0);
        assert_eq!(scan(&data).unwrap_err().problem, Problem::NotZip);
    }

    #[test]
    fn rejects_a_zip64_locator() {
        let mut data = Vec::new();
        data.extend_from_slice(&SIG_ZIP64_LOCATOR.to_le_bytes());
        data.extend_from_slice(&[0; 16]);
        data.extend_from_slice(&eocd(0, 0, 0, 0xFFFF, 0, 0));
        assert_eq!(scan(&data).unwrap_err().problem, Problem::Unsupported);
    }

    #[test]
    fn rejects_zip64_sentinels() {
        for data in [
            eocd(0, 0, 0xFFFF, 0xFFFF, 0, 0),
            eocd(0, 0, 0, 1, 0xFFFF_FFFF, 0),
            eocd(0, 0, 0, 1, 0, 0xFFFF_FFFF),
        ] {
            assert_eq!(scan(&data).unwrap_err().problem, Problem::Unsupported);
        }
    }

    #[test]
    fn rejects_multi_disk_archives() {
        for data in [
            eocd(1, 0, 1, 1, 0, 0),
            eocd(0, 1, 1, 1, 0, 0),
            eocd(0, 0, 1, 2, 0, 0),
        ] {
            assert_eq!(scan(&data).unwrap_err().problem, Problem::Unsupported);
        }
    }

    #[test]
    fn rejects_too_many_entries() {
        let data = eocd(0, 0, 4097, 4097, 0, 0);
        assert_eq!(scan(&data).unwrap_err().problem, Problem::TooLarge);
    }

    #[test]
    fn rejects_an_oversize_central_directory() {
        let mut data = vec![0; 16];
        let cd_offset = data.len() as u32;
        data.extend_from_slice(&eocd(0, 0, 0, 0, 4 * 1024 * 1024 + 1, cd_offset));
        assert_eq!(scan(&data).unwrap_err().problem, Problem::TooLarge);
    }

    #[test]
    fn rejects_a_central_directory_that_overruns_the_file() {
        let data = eocd(0, 0, 1, 1, 46, 22);
        assert_eq!(scan(&data).unwrap_err().problem, Problem::Invalid);
    }

    #[test]
    fn rejects_a_nonempty_central_directory_with_no_entries() {
        let mut data = vec![0; 10];
        let cd_offset = data.len() as u32;
        data.extend_from_slice(&eocd(0, 0, 0, 0, 10, cd_offset));
        assert_eq!(scan(&data).unwrap_err().problem, Problem::Invalid);
    }
}
