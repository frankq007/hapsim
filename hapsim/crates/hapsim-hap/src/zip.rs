//! ZIP reader for HAP preflight (P4-A).
//!
//! Only the central directory is trusted: entry names, compression method,
//! flags, declared sizes and local-header offsets come from it.  The local
//! header is re-read to locate the data (and to prove the signature), but its
//! size fields never decide an allocation.
//!
//! Every structural problem maps to one of the crate's reason tokens:
//! [`Problem::NotZip`] (`hap-not-zip`), [`Problem::Unsupported`]
//! (`hap-zip-unsupported`: ZIP64, multi-disk, encrypted entries, compression
//! methods other than stored/deflate), [`Problem::Unsafe`] (`hap-zip-unsafe`:
//! path escapes, NUL, backslashes, absolute paths, symbolic links),
//! [`Problem::TooLarge`] (`hap-entry-too-large`: file/central-directory/entry
//! limits) and [`Problem::Invalid`] (`hap-zip-invalid`: malformed structures,
//! bad CRC, duplicate target entries).

use crate::inflate::inflate;

pub(crate) const SIG_EOCD: u32 = 0x0605_4b50;
pub(crate) const SIG_CENTRAL: u32 = 0x0201_4b50;
pub(crate) const SIG_LOCAL: u32 = 0x0403_4b50;
pub(crate) const SIG_ZIP64_LOCATOR: u32 = 0x0706_4b50;

pub(crate) const FLAG_ENCRYPTED: u16 = 0x0001;
pub(crate) const FLAG_STRONG_ENCRYPTION: u16 = 0x0040;
pub(crate) const METHOD_STORED: u16 = 0;
pub(crate) const METHOD_DEFLATE: u16 = 8;

/// Largest accepted HAP file.
pub const MAX_HAP_BYTES: u64 = 64 * 1024 * 1024;
/// Largest accepted number of central-directory entries.
pub const MAX_ENTRIES: usize = 4096;
/// Largest accepted central directory.
pub const MAX_CENTRAL_DIR_BYTES: u64 = 4 * 1024 * 1024;
/// Largest accepted uncompressed metadata entry (`module.json`/`config.json`).
pub const MAX_METADATA_ENTRY_BYTES: usize = 1024 * 1024;
/// Largest accepted sum of declared uncompressed sizes across all entries.
pub const MAX_TOTAL_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    NotZip,
    Unsupported,
    Unsafe,
    Invalid,
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZipError {
    pub problem: Problem,
    pub detail: String,
}

impl ZipError {
    fn new(problem: Problem, detail: impl Into<String>) -> Self {
        ZipError {
            problem,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CentralEntry {
    pub name: String,
    pub method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_offset: u64,
}

fn read_u16(data: &[u8], offset: usize) -> Result<u16, ZipError> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| ZipError::new(Problem::Invalid, "truncated 16-bit field"))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, ZipError> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| ZipError::new(Problem::Invalid, "truncated 32-bit field"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Find the end-of-central-directory record.  The record must end exactly at
/// the end of the file (a comment may follow it); trailing bytes are refused.
fn find_eocd(data: &[u8]) -> Result<usize, ZipError> {
    if data.len() < 22 {
        return Err(ZipError::new(Problem::NotZip, "file is shorter than an EOCD record"));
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
    Err(ZipError::new(
        Problem::NotZip,
        "no end-of-central-directory record at the end of the file",
    ))
}

/// Parse and validate the central directory.  Only the entries are returned;
/// nothing is decompressed here.
pub(crate) fn read_central_directory(data: &[u8]) -> Result<Vec<CentralEntry>, ZipError> {
    let eocd = find_eocd(data)?;
    let disk = read_u16(data, eocd + 4)?;
    let central_disk = read_u16(data, eocd + 6)?;
    let entries_disk = read_u16(data, eocd + 8)?;
    let entries_total = read_u16(data, eocd + 10)?;
    let cd_size = read_u32(data, eocd + 12)?;
    let cd_offset = read_u32(data, eocd + 16)?;

    // The ZIP64 locator sits immediately before the EOCD record.
    if eocd >= 20 && read_u32(data, eocd - 20).ok() == Some(SIG_ZIP64_LOCATOR) {
        return Err(ZipError::new(
            Problem::Unsupported,
            "ZIP64 archives are not supported",
        ));
    }
    if disk != 0 || central_disk != 0 || entries_disk != entries_total {
        return Err(ZipError::new(
            Problem::Unsupported,
            "multi-disk archives are not supported",
        ));
    }
    if entries_total == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        return Err(ZipError::new(
            Problem::Unsupported,
            "ZIP64 archives are not supported",
        ));
    }
    let count = entries_total as usize;
    if count > MAX_ENTRIES {
        return Err(ZipError::new(
            Problem::TooLarge,
            format!("{count} entries exceed the {MAX_ENTRIES}-entry limit"),
        ));
    }
    if cd_size as u64 > MAX_CENTRAL_DIR_BYTES {
        return Err(ZipError::new(
            Problem::TooLarge,
            format!("central directory is {cd_size} bytes, over the {MAX_CENTRAL_DIR_BYTES}-byte limit"),
        ));
    }
    let cd_start = cd_offset as usize;
    let cd_end = cd_start
        .checked_add(cd_size as usize)
        .ok_or_else(|| ZipError::new(Problem::Invalid, "central directory offset overflow"))?;
    if cd_end > data.len() || cd_end > eocd {
        return Err(ZipError::new(
            Problem::Invalid,
            "central directory extends past the EOCD record",
        ));
    }

    let mut entries = Vec::with_capacity(count);
    let mut pos = cd_start;
    let mut total_uncompressed: u64 = 0;
    for _ in 0..count {
        if pos + 46 > cd_end {
            return Err(ZipError::new(Problem::Invalid, "truncated central directory entry"));
        }
        if read_u32(data, pos)? != SIG_CENTRAL {
            return Err(ZipError::new(
                Problem::Invalid,
                "bad central directory entry signature",
            ));
        }
        let flags = read_u16(data, pos + 8)?;
        let method = read_u16(data, pos + 10)?;
        let crc32 = read_u32(data, pos + 16)?;
        let compressed_size = read_u32(data, pos + 20)? as u64;
        let uncompressed_size = read_u32(data, pos + 24)? as u64;
        let name_len = read_u16(data, pos + 28)? as usize;
        let extra_len = read_u16(data, pos + 30)? as usize;
        let comment_len = read_u16(data, pos + 32)? as usize;
        let disk_start = read_u16(data, pos + 34)?;
        let external_attrs = read_u32(data, pos + 38)?;
        let local_offset = read_u32(data, pos + 42)? as u64;

        let name_start = pos + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| ZipError::new(Problem::Invalid, "entry name length overflow"))?;
        let extra_end = name_end
            .checked_add(extra_len)
            .and_then(|end| end.checked_add(comment_len))
            .ok_or_else(|| ZipError::new(Problem::Invalid, "entry record length overflow"))?;
        if extra_end > cd_end {
            return Err(ZipError::new(
                Problem::Invalid,
                "central directory entry overruns its record",
            ));
        }
        let name_bytes = &data[name_start..name_end];
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| ZipError::new(Problem::Invalid, "entry name is not UTF-8"))?;

        if disk_start != 0 {
            return Err(ZipError::new(
                Problem::Unsupported,
                format!("entry {name:?} starts on another disk"),
            ));
        }
        if compressed_size == 0xFFFF_FFFF || uncompressed_size == 0xFFFF_FFFF {
            return Err(ZipError::new(
                Problem::Unsupported,
                "ZIP64 archives are not supported",
            ));
        }
        if flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0 {
            return Err(ZipError::new(
                Problem::Unsupported,
                format!("entry {name:?} is encrypted"),
            ));
        }
        if method != METHOD_STORED && method != METHOD_DEFLATE {
            return Err(ZipError::new(
                Problem::Unsupported,
                format!("entry {name:?} uses compression method {method}"),
            ));
        }
        if extra_has_zip64(&data[name_end..name_end + extra_len]) {
            return Err(ZipError::new(
                Problem::Unsupported,
                "ZIP64 archives are not supported",
            ));
        }

        validate_name(name)?;
        if is_symlink(external_attrs) {
            return Err(ZipError::new(
                Problem::Unsafe,
                format!("entry {name:?} is a symbolic link"),
            ));
        }

        total_uncompressed = total_uncompressed
            .checked_add(uncompressed_size)
            .ok_or_else(|| ZipError::new(Problem::TooLarge, "declared sizes overflow"))?;
        if total_uncompressed > MAX_TOTAL_UNCOMPRESSED_BYTES {
            return Err(ZipError::new(
                Problem::TooLarge,
                "declared uncompressed total exceeds the 64 MiB limit",
            ));
        }
        if is_target(name) && uncompressed_size > MAX_METADATA_ENTRY_BYTES as u64 {
            return Err(ZipError::new(
                Problem::TooLarge,
                format!(
                    "entry {name:?} declares {uncompressed_size} bytes, over the 1 MiB metadata limit"
                ),
            ));
        }

        entries.push(CentralEntry {
            name: name.to_string(),
            method,
            crc32,
            compressed_size,
            uncompressed_size,
            local_offset,
        });
        pos = extra_end;
    }
    if pos != cd_end {
        return Err(ZipError::new(
            Problem::Invalid,
            "central directory size does not match its entries",
        ));
    }
    // Duplicate metadata entries make the preflight ambiguous; refuse rather
    // than silently picking one.
    for target in ["module.json", "config.json"] {
        if entries.iter().filter(|entry| entry.name == target).count() > 1 {
            return Err(ZipError::new(
                Problem::Invalid,
                format!("duplicate {target} entry"),
            ));
        }
    }
    Ok(entries)
}

fn extra_has_zip64(extra: &[u8]) -> bool {
    let mut pos = 0;
    while pos + 4 <= extra.len() {
        let id = u16::from_le_bytes([extra[pos], extra[pos + 1]]);
        let len = u16::from_le_bytes([extra[pos + 2], extra[pos + 3]]) as usize;
        if id == 0x0001 {
            return true;
        }
        pos += 4 + len;
    }
    false
}

fn is_target(name: &str) -> bool {
    name == "module.json" || name == "config.json"
}

fn is_symlink(external_attrs: u32) -> bool {
    // Unix mode lives in the high 16 bits; S_IFLNK is 0o120000.
    (external_attrs >> 16) & 0o170000 == 0o120000
}

/// Reject names that could escape the extraction root or alias a parent.
fn validate_name(name: &str) -> Result<(), ZipError> {
    let unsafe_name = |why: &str| {
        ZipError::new(
            Problem::Unsafe,
            format!("entry name {name:?} is unsafe: {why}"),
        )
    };
    if name.is_empty() {
        return Err(unsafe_name("empty name"));
    }
    if name.bytes().any(|byte| byte == 0) {
        return Err(unsafe_name("contains NUL"));
    }
    if name.starts_with('/') {
        return Err(unsafe_name("absolute path"));
    }
    if name.contains('\\') {
        return Err(unsafe_name("backslash separator"));
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(unsafe_name("drive-letter path"));
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    for component in trimmed.split('/') {
        if component.is_empty() {
            return Err(unsafe_name("empty path component"));
        }
        if component == "." || component == ".." {
            return Err(unsafe_name("'.' or '..' component"));
        }
    }
    Ok(())
}

/// Read one central entry, inflating at most its declared size (and never
/// more than the caller's `limit`).
pub(crate) fn extract(data: &[u8], entry: &CentralEntry) -> Result<Vec<u8>, ZipError> {
    let entry_name = &entry.name;
    let invalid = |why: String| ZipError::new(Problem::Invalid, format!("{entry_name}: {why}"));

    let local = entry.local_offset as usize;
    let fixed_end = local
        .checked_add(30)
        .ok_or_else(|| invalid("local header offset overflow".into()))?;
    if fixed_end > data.len() {
        return Err(invalid("local header is out of bounds".into()));
    }
    if read_u32(data, local)? != SIG_LOCAL {
        return Err(invalid("bad local header signature".into()));
    }
    let local_flags = read_u16(data, local + 6)?;
    let local_method = read_u16(data, local + 8)?;
    let name_len = read_u16(data, local + 26)? as usize;
    let extra_len = read_u16(data, local + 28)? as usize;
    if local_method != entry.method {
        return Err(invalid("local header compression method differs from the central directory".into()));
    }
    if local_flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0 {
        return Err(ZipError::new(
            Problem::Unsupported,
            format!("entry {entry_name:?} is encrypted"),
        ));
    }
    let name_start = local + 30;
    let name_end = name_start
        .checked_add(name_len)
        .ok_or_else(|| invalid("local name length overflow".into()))?;
    let extra_end = name_end
        .checked_add(extra_len)
        .ok_or_else(|| invalid("local extra length overflow".into()))?;
    if extra_end > data.len() {
        return Err(invalid("local header overruns the file".into()));
    }
    if &data[name_start..name_end] != entry_name.as_bytes() {
        return Err(invalid("local header name differs from the central directory".into()));
    }
    if extra_has_zip64(&data[name_end..extra_end]) {
        return Err(ZipError::new(
            Problem::Unsupported,
            "ZIP64 archives are not supported",
        ));
    }
    let data_start = extra_end;
    let compressed = entry.compressed_size as usize;
    let data_end = data_start
        .checked_add(compressed)
        .ok_or_else(|| invalid("compressed size overflow".into()))?;
    if data_end > data.len() {
        return Err(invalid("entry data overruns the file".into()));
    }
    let payload = &data[data_start..data_end];

    let limit = MAX_METADATA_ENTRY_BYTES.min(entry.uncompressed_size as usize);
    let output = match entry.method {
        METHOD_STORED => {
            if entry.compressed_size != entry.uncompressed_size {
                return Err(invalid("stored entry sizes differ".into()));
            }
            if payload.len() > limit {
                return Err(ZipError::new(
                    Problem::TooLarge,
                    format!("entry {entry_name:?} exceeds the 1 MiB metadata limit"),
                ));
            }
            payload.to_vec()
        }
        METHOD_DEFLATE => inflate(payload, limit).map_err(|err| match err {
            crate::inflate::InflateError::TooLarge => ZipError::new(
                Problem::TooLarge,
                format!(
                    "entry {entry_name:?} inflates past its declared/limit size (1 MiB cap)"
                ),
            ),
            other => invalid(other.to_string()),
        })?,
        _ => unreachable!("methods were validated in the central directory"),
    };
    if output.len() as u64 != entry.uncompressed_size {
        return Err(invalid(format!(
            "decompressed {} bytes, central directory declares {}",
            output.len(),
            entry.uncompressed_size
        )));
    }
    if crc32(&output) != entry.crc32 {
        return Err(invalid("CRC-32 mismatch".into()));
    }
    Ok(output)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build one stored/deflated entry plus a central directory.  The test
    /// writer is intentionally independent of the reader.
    struct Builder {
        body: Vec<u8>,
        central: Vec<u8>,
        count: u16,
    }

    impl Builder {
        fn new() -> Self {
            Builder {
                body: Vec::new(),
                central: Vec::new(),
                count: 0,
            }
        }

        fn entry(
            &mut self,
            name: &str,
            data: &[u8],
            method: u16,
            flags: u16,
            external_attrs: u32,
            stored_payload: Option<&[u8]>,
            declared_uncompressed: Option<u32>,
        ) {
            self.entry_at(
                name,
                data,
                method,
                flags,
                external_attrs,
                stored_payload,
                declared_uncompressed,
                false,
            );
        }

        #[allow(clippy::too_many_arguments)]
        fn entry_at(
            &mut self,
            name: &str,
            data: &[u8],
            method: u16,
            flags: u16,
            external_attrs: u32,
            payload: Option<&[u8]>,
            declared_uncompressed: Option<u32>,
            truncate_crc: bool,
        ) {
            let local_offset = self.body.len() as u32;
            let crc = if truncate_crc { 0 } else { crc32(data) };
            let (payload, compressed_size) = match payload {
                Some(payload) => (payload.to_vec(), payload.len()),
                None => (deflate(data), 0),
            };
            let compressed_size = if payload.is_empty() {
                compressed_size
            } else {
                payload.len()
            };
            self.body.extend_from_slice(&SIG_LOCAL.to_le_bytes());
            self.body.extend_from_slice(&20u16.to_le_bytes());
            self.body.extend_from_slice(&flags.to_le_bytes());
            self.body.extend_from_slice(&method.to_le_bytes());
            self.body.extend_from_slice(&0u16.to_le_bytes());
            self.body.extend_from_slice(&0u16.to_le_bytes());
            self.body.extend_from_slice(&crc.to_le_bytes());
            self.body.extend_from_slice(&(compressed_size as u32).to_le_bytes());
            self.body.extend_from_slice(
                &declared_uncompressed
                    .unwrap_or(data.len() as u32)
                    .to_le_bytes(),
            );
            self.body.extend_from_slice(&(name.len() as u16).to_le_bytes());
            self.body.extend_from_slice(&0u16.to_le_bytes());
            self.body.extend_from_slice(name.as_bytes());
            self.body.extend_from_slice(&payload);

            self.central.extend_from_slice(&SIG_CENTRAL.to_le_bytes());
            self.central.extend_from_slice(&20u16.to_le_bytes());
            self.central.extend_from_slice(&20u16.to_le_bytes());
            self.central.extend_from_slice(&flags.to_le_bytes());
            self.central.extend_from_slice(&method.to_le_bytes());
            self.central.extend_from_slice(&0u16.to_le_bytes());
            self.central.extend_from_slice(&0u16.to_le_bytes());
            self.central.extend_from_slice(&crc.to_le_bytes());
            self.central.extend_from_slice(&(compressed_size as u32).to_le_bytes());
            self.central.extend_from_slice(
                &declared_uncompressed
                    .unwrap_or(data.len() as u32)
                    .to_le_bytes(),
            );
            self.central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            self.central.extend_from_slice(&0u16.to_le_bytes());
            self.central.extend_from_slice(&0u16.to_le_bytes());
            self.central.extend_from_slice(&0u16.to_le_bytes());
            self.central.extend_from_slice(&0u16.to_le_bytes());
            self.central.extend_from_slice(&external_attrs.to_le_bytes());
            self.central.extend_from_slice(&local_offset.to_le_bytes());
            self.central.extend_from_slice(name.as_bytes());
            self.count += 1;
        }

        fn finish(self) -> Vec<u8> {
            let cd_offset = self.body.len() as u32;
            let cd_size = self.central.len() as u32;
            let mut out = self.body;
            out.extend_from_slice(&self.central);
            out.extend_from_slice(&SIG_EOCD.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&self.count.to_le_bytes());
            out.extend_from_slice(&self.count.to_le_bytes());
            out.extend_from_slice(&cd_size.to_le_bytes());
            out.extend_from_slice(&cd_offset.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out
        }
    }

    fn deflate(data: &[u8]) -> Vec<u8> {
        crate::tests::deflate(data)
    }

    fn read_one(name: &str, data: &[u8]) -> Result<Vec<u8>, ZipError> {
        let mut builder = Builder::new();
        builder.entry(name, data, METHOD_DEFLATE, 0, 0, None, None);
        let zip = builder.finish();
        let entries = read_central_directory(&zip)?;
        assert_eq!(entries.len(), 1);
        extract(&zip, &entries[0])
    }

    #[test]
    fn round_trips_a_deflated_entry() {
        let text = b"{\"a\":1}";
        assert_eq!(read_one("module.json", text).unwrap(), text);
    }

    #[test]
    fn round_trips_a_stored_entry() {
        let mut builder = Builder::new();
        let text = b"stored";
        builder.entry("module.json", text, METHOD_STORED, 0, 0, Some(text), None);
        let zip = builder.finish();
        let entries = read_central_directory(&zip).unwrap();
        assert_eq!(extract(&zip, &entries[0]).unwrap(), text);
    }

    #[test]
    fn rejects_non_zip_bytes() {
        let err = read_central_directory(b"not a zip at all").unwrap_err();
        assert_eq!(err.problem, Problem::NotZip);
    }

    #[test]
    fn rejects_a_truncated_archive() {
        let mut builder = Builder::new();
        builder.entry("module.json", b"{}", METHOD_DEFLATE, 0, 0, None, None);
        let mut zip = builder.finish();
        zip.truncate(zip.len() - 8);
        assert_eq!(read_central_directory(&zip).unwrap_err().problem, Problem::NotZip);
    }

    #[test]
    fn rejects_a_missing_eocd_signature() {
        let mut builder = Builder::new();
        builder.entry("module.json", b"{}", METHOD_DEFLATE, 0, 0, None, None);
        let mut zip = builder.finish();
        // Overwrite only the EOCD magic; every other EOCD field stays valid,
        // so only the signature check can refuse it.
        let eocd = zip.len() - 22;
        zip[eocd] ^= 0xFF;
        assert_eq!(read_central_directory(&zip).unwrap_err().problem, Problem::NotZip);
    }

    #[test]
    fn rejects_a_corrupt_central_signature() {
        let mut builder = Builder::new();
        builder.entry("module.json", b"{}", METHOD_DEFLATE, 0, 0, None, None);
        let mut zip = builder.finish();
        let cd = zip.len() - 22 - (46 + "module.json".len());
        zip[cd] ^= 0xFF;
        assert_eq!(read_central_directory(&zip).unwrap_err().problem, Problem::Invalid);
    }

    #[test]
    fn rejects_path_escapes_and_absolute_names() {
        for name in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "C:/evil",
            "a\\b",
            ".",
            "..",
            "",
            "a//b",
            "nul\0name",
        ] {
            let mut builder = Builder::new();
            builder.entry(name, b"x", METHOD_DEFLATE, 0, 0, None, None);
            let zip = builder.finish();
            assert_eq!(
                read_central_directory(&zip).unwrap_err().problem,
                Problem::Unsafe,
                "name {name:?} was accepted"
            );
        }
    }

    #[test]
    fn accepts_a_directory_entry() {
        let mut builder = Builder::new();
        builder.entry("ets/", b"", METHOD_STORED, 0, 0x10, Some(b""), None);
        builder.entry("module.json", b"{}", METHOD_DEFLATE, 0, 0, None, None);
        let zip = builder.finish();
        assert_eq!(read_central_directory(&zip).unwrap().len(), 2);
    }

    #[test]
    fn rejects_a_symlink_entry() {
        let mut builder = Builder::new();
        builder.entry(
            "link",
            b"/etc/passwd",
            METHOD_STORED,
            0,
            0o120777 << 16,
            Some(b"/etc/passwd"),
            None,
        );
        let zip = builder.finish();
        assert_eq!(read_central_directory(&zip).unwrap_err().problem, Problem::Unsafe);
    }

    #[test]
    fn rejects_encryption_and_unsupported_methods() {
        let mut builder = Builder::new();
        builder.entry("module.json", b"{}", METHOD_DEFLATE, FLAG_ENCRYPTED, 0, None, None);
        assert_eq!(
            read_central_directory(&builder.finish()).unwrap_err().problem,
            Problem::Unsupported
        );

        let mut builder = Builder::new();
        builder.entry("module.json", b"{}", 12, 0, 0, None, None);
        assert_eq!(
            read_central_directory(&builder.finish()).unwrap_err().problem,
            Problem::Unsupported
        );
    }

    #[test]
    fn rejects_zip64_markers() {
        let mut builder = Builder::new();
        builder.entry("module.json", b"{}", METHOD_DEFLATE, 0, 0, None, None);
        let mut zip = builder.finish();
        let eocd = zip.len() - 22;
        zip[eocd + 10..eocd + 12].copy_from_slice(&0xFFFFu16.to_le_bytes());
        assert_eq!(
            read_central_directory(&zip).unwrap_err().problem,
            Problem::Unsupported
        );
    }

    #[test]
    fn rejects_a_crc_mismatch() {
        let mut builder = Builder::new();
        builder.entry_at(
            "module.json",
            b"{}",
            METHOD_DEFLATE,
            0,
            0,
            None,
            None,
            true,
        );
        let zip = builder.finish();
        let entries = read_central_directory(&zip).unwrap();
        assert_eq!(extract(&zip, &entries[0]).unwrap_err().problem, Problem::Invalid);
    }

    #[test]
    fn rejects_declared_size_over_the_metadata_limit() {
        let mut builder = Builder::new();
        builder.entry(
            "module.json",
            b"{}",
            METHOD_DEFLATE,
            0,
            0,
            None,
            Some(2 * 1024 * 1024),
        );
        assert_eq!(
            read_central_directory(&builder.finish()).unwrap_err().problem,
            Problem::TooLarge
        );
    }

    #[test]
    fn caps_inflate_output_at_the_declared_size() {
        let payload = deflate(&vec![b'a'; 2000]);
        let mut builder = Builder::new();
        builder.entry(
            "module.json",
            &vec![b'a'; 2000],
            METHOD_DEFLATE,
            0,
            0,
            Some(&payload),
            Some(100),
        );
        let zip = builder.finish();
        let entries = read_central_directory(&zip).unwrap();
        assert_eq!(extract(&zip, &entries[0]).unwrap_err().problem, Problem::TooLarge);
    }

    #[test]
    fn rejects_a_central_directory_over_the_size_limit() {
        let mut zip = vec![0u8; 0];
        zip.extend_from_slice(&SIG_EOCD.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&(MAX_CENTRAL_DIR_BYTES as u32 + 1).to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        assert_eq!(read_central_directory(&zip).unwrap_err().problem, Problem::TooLarge);
    }

    #[test]
    fn rejects_a_declared_total_over_the_limit() {
        let mut builder = Builder::new();
        builder.entry("a.bin", b"x", METHOD_DEFLATE, 0, 0, None, Some(40 * 1024 * 1024));
        builder.entry("b.bin", b"x", METHOD_DEFLATE, 0, 0, None, Some(40 * 1024 * 1024));
        assert_eq!(
            read_central_directory(&builder.finish()).unwrap_err().problem,
            Problem::TooLarge
        );
    }

    #[test]
    fn rejects_more_than_the_entry_limit() {
        // One central header repeated 4097 times, without local data: the
        // count limit is checked before the entries are walked.
        let mut zip = vec![0u8; 0];
        zip.extend_from_slice(&SIG_EOCD.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&(MAX_ENTRIES as u16 + 1).to_le_bytes());
        zip.extend_from_slice(&(MAX_ENTRIES as u16 + 1).to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        assert_eq!(read_central_directory(&zip).unwrap_err().problem, Problem::TooLarge);
    }
}
