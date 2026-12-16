//! Standard PKZIP reader and writer supporting Store (0) and Deflate (8) via `flate2` + `crc32fast`,
//! with strict security caps against zip-slip path traversal, duplicate entries, CRC-32 tampering,
//! and zip bombs. Supports both `.soraw` and `.auraw` archive extensions.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use super::{WidgetPkgError, WidgetPkgResult};

/// Maximum compressed archive size accepted (4 MiB).
pub const MAX_ARCHIVE_COMPRESSED_BYTES: usize = 4 * 1024 * 1024;

/// Maximum total uncompressed payload across all entries (8 MiB).
pub const MAX_ARCHIVE_UNCOMPRESSED_BYTES: usize = 8 * 1024 * 1024;

/// Maximum number of entries permitted in a widget archive.
pub const MAX_ARCHIVE_ENTRIES: usize = 64;

/// Supported widget package archive file extensions.
pub const SUPPORTED_ARCHIVE_EXTENSIONS: &[&str] = &["soraw", "auraw"];

const SIG_LOCAL_FILE_HEADER: u32 = 0x0403_4b50;
const SIG_CENTRAL_DIR_HEADER: u32 = 0x0201_4b50;
const SIG_END_OF_CENTRAL_DIR: u32 = 0x0605_4b50;

const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

/// Returns `true` if `path` has a `.soraw` or `.auraw` extension (case-insensitive).
pub fn is_supported_archive_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            SUPPORTED_ARCHIVE_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
        .unwrap_or(false)
}

/// Validates and normalizes an archive or relative asset path, rejecting path traversal,
/// absolute/drive paths, backslashes, and NUL bytes.
pub fn validate_entry_path(raw: &str) -> WidgetPkgResult<String> {
    if raw.is_empty() {
        return Err(WidgetPkgError::SecurityViolation(
            "archive entry path cannot be empty".into(),
        ));
    }
    if raw.contains('\0') {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "archive entry path contains NUL byte: {raw:?}"
        )));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "absolute archive entry path rejected: `{raw}`"
        )));
    }
    if raw.contains(':') {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "drive-letter or colon in archive entry path rejected: `{raw}`"
        )));
    }
    if raw.contains('\\') {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "backslash in archive entry path rejected: `{raw}`"
        )));
    }

    let trimmed = raw.strip_suffix('/').unwrap_or(raw);
    if trimmed.is_empty() {
        return Err(WidgetPkgError::SecurityViolation(
            "archive entry path cannot be root slash".into(),
        ));
    }

    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "path traversal or empty segment rejected: `{raw}`"
            )));
        }
    }

    Ok(raw.to_string())
}

/// Reads and verifies all file entries from a standard PKZIP buffer (`.soraw` / `.auraw`).
pub fn read_zip_archive(bytes: &[u8]) -> WidgetPkgResult<BTreeMap<String, Vec<u8>>> {
    if bytes.len() > MAX_ARCHIVE_COMPRESSED_BYTES {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "archive size {} bytes exceeds maximum {} bytes",
            bytes.len(),
            MAX_ARCHIVE_COMPRESSED_BYTES
        )));
    }
    if bytes.len() < 22 {
        return Err(WidgetPkgError::Archive(
            "archive too small to contain ZIP End-of-Central-Directory".into(),
        ));
    }

    let eocd_pos = find_eocd(bytes).ok_or_else(|| {
        WidgetPkgError::Archive("missing ZIP End-of-Central-Directory signature".into())
    })?;

    let disk_no = read_u16_le(bytes, eocd_pos + 4)?;
    let cd_disk = read_u16_le(bytes, eocd_pos + 6)?;
    let entries_on_disk = read_u16_le(bytes, eocd_pos + 8)?;
    let total_entries = read_u16_le(bytes, eocd_pos + 10)?;
    let cd_size = read_u32_le(bytes, eocd_pos + 12)? as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16)? as usize;

    if disk_no != 0 || cd_disk != 0 || entries_on_disk != total_entries {
        return Err(WidgetPkgError::Archive(
            "multi-disk ZIP archives are not supported".into(),
        ));
    }
    if total_entries as usize > MAX_ARCHIVE_ENTRIES {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "archive entry count {total_entries} exceeds maximum {MAX_ARCHIVE_ENTRIES}"
        )));
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| WidgetPkgError::Archive("central directory offset overflow".into()))?;
    if cd_end > eocd_pos {
        return Err(WidgetPkgError::Archive(
            "central directory extends past End-of-Central-Directory".into(),
        ));
    }

    let mut result = BTreeMap::new();
    let mut cursor = cd_offset;
    let mut total_uncompressed: usize = 0;

    for _ in 0..total_entries {
        if cursor + 46 > cd_end {
            return Err(WidgetPkgError::Archive(
                "truncated central directory entry".into(),
            ));
        }
        let sig = read_u32_le(bytes, cursor)?;
        if sig != SIG_CENTRAL_DIR_HEADER {
            return Err(WidgetPkgError::Archive(format!(
                "invalid central directory header signature 0x{sig:08x}"
            )));
        }

        let flags = read_u16_le(bytes, cursor + 8)?;
        let method = read_u16_le(bytes, cursor + 10)?;
        let expected_crc = read_u32_le(bytes, cursor + 16)?;
        let comp_size = read_u32_le(bytes, cursor + 20)? as usize;
        let uncomp_size = read_u32_le(bytes, cursor + 24)? as usize;
        let name_len = read_u16_le(bytes, cursor + 28)? as usize;
        let extra_len = read_u16_le(bytes, cursor + 30)? as usize;
        let comment_len = read_u16_le(bytes, cursor + 32)? as usize;
        let local_offset = read_u32_le(bytes, cursor + 42)? as usize;

        if flags & 0x0001 != 0 {
            return Err(WidgetPkgError::SecurityViolation(
                "encrypted ZIP entries are not supported".into(),
            ));
        }

        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .ok_or_else(|| WidgetPkgError::Archive("filename length overflow".into()))?;
        let next_cursor = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| WidgetPkgError::Archive("central directory entry overflow".into()))?;
        if next_cursor > cd_end {
            return Err(WidgetPkgError::Archive(
                "central directory entry exceeds bounds".into(),
            ));
        }

        let raw_name = std::str::from_utf8(&bytes[name_start..name_end]).map_err(|_| {
            WidgetPkgError::Archive("archive entry filename is not valid UTF-8".into())
        })?;
        let name = validate_entry_path(raw_name)?;
        cursor = next_cursor;

        // Skip valid directory marker entries (0-byte entries ending with `/`)
        if name.ends_with('/') {
            if uncomp_size != 0 || comp_size != 0 {
                return Err(WidgetPkgError::Archive(format!(
                    "directory entry `{name}` has non-zero payload"
                )));
            }
            continue;
        }

        if result.contains_key(&name) {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "duplicate archive entry rejected: `{name}`"
            )));
        }

        let remaining_budget = MAX_ARCHIVE_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        if uncomp_size > remaining_budget {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "uncompressed archive size exceeds maximum {MAX_ARCHIVE_UNCOMPRESSED_BYTES} bytes"
            )));
        }

        // Parse corresponding Local File Header
        if local_offset + 30 > cd_offset {
            return Err(WidgetPkgError::Archive(format!(
                "local file header out of bounds for `{name}`"
            )));
        }
        let local_sig = read_u32_le(bytes, local_offset)?;
        if local_sig != SIG_LOCAL_FILE_HEADER {
            return Err(WidgetPkgError::Archive(format!(
                "invalid local file header signature for `{name}`"
            )));
        }
        let local_flags = read_u16_le(bytes, local_offset + 6)?;
        let local_crc = read_u32_le(bytes, local_offset + 14)?;
        let local_name_len = read_u16_le(bytes, local_offset + 26)? as usize;
        let local_extra_len = read_u16_le(bytes, local_offset + 28)? as usize;

        let data_start = local_offset
            .checked_add(30)
            .and_then(|v| v.checked_add(local_name_len))
            .and_then(|v| v.checked_add(local_extra_len))
            .ok_or_else(|| WidgetPkgError::Archive("local header offset overflow".into()))?;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| WidgetPkgError::Archive("compressed data size overflow".into()))?;
        if data_end > cd_offset {
            return Err(WidgetPkgError::Archive(format!(
                "compressed payload out of bounds for `{name}`"
            )));
        }

        let compressed = &bytes[data_start..data_end];
        let decompressed = match method {
            METHOD_STORE => {
                if comp_size != uncomp_size {
                    return Err(WidgetPkgError::Archive(format!(
                        "stored entry `{name}` has mismatched compressed/uncompressed sizes"
                    )));
                }
                compressed.to_vec()
            }
            METHOD_DEFLATE => {
                // Hard cap reader at remaining_budget + 1 so forged header sizes cannot trigger OOM.
                let cap = remaining_budget as u64 + 1;
                let mut decoder = DeflateDecoder::new(compressed).take(cap);
                let mut out = Vec::with_capacity(uncomp_size.min(remaining_budget).min(64 * 1024));
                decoder.read_to_end(&mut out).map_err(|e| {
                    WidgetPkgError::Archive(format!("deflate decode failed for `{name}`: {e}"))
                })?;
                if out.len() > remaining_budget {
                    return Err(WidgetPkgError::SecurityViolation(format!(
                        "zip bomb detected: `{name}` decompressed past {MAX_ARCHIVE_UNCOMPRESSED_BYTES} byte cap"
                    )));
                }
                if out.len() != uncomp_size {
                    return Err(WidgetPkgError::SecurityViolation(format!(
                        "size mismatch for `{name}`: header declared {uncomp_size} bytes, got {}",
                        out.len()
                    )));
                }
                out
            }
            other => {
                return Err(WidgetPkgError::Archive(format!(
                    "unsupported ZIP compression method {other} for `{name}`"
                )));
            }
        };

        let actual_crc = crc32fast::hash(&decompressed);
        if actual_crc != expected_crc {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "CRC-32 mismatch for `{name}`: expected 0x{expected_crc:08x}, got 0x{actual_crc:08x}"
            )));
        }
        // If data descriptor bit (bit 3) is clear, local header CRC must also agree.
        if local_flags & 0x0008 == 0 && local_crc != expected_crc {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "local header CRC-32 mismatch for `{name}`"
            )));
        }

        total_uncompressed = total_uncompressed
            .checked_add(decompressed.len())
            .ok_or_else(|| {
                WidgetPkgError::SecurityViolation("uncompressed size overflow".into())
            })?;
        result.insert(name, decompressed);
    }

    Ok(result)
}

/// Writes a deterministic standard PKZIP archive (`.soraw` / `.auraw`) from validated entries.
pub fn write_zip_archive(entries: &BTreeMap<String, Vec<u8>>) -> WidgetPkgResult<Vec<u8>> {
    if entries.len() > MAX_ARCHIVE_ENTRIES {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "entry count {} exceeds maximum {MAX_ARCHIVE_ENTRIES}",
            entries.len()
        )));
    }

    let mut total_uncompressed = 0usize;
    for (name, data) in entries {
        let validated = validate_entry_path(name)?;
        if validated.ends_with('/') {
            return Err(WidgetPkgError::Archive(format!(
                "cannot write directory-only entry `{validated}`"
            )));
        }
        total_uncompressed = total_uncompressed
            .checked_add(data.len())
            .ok_or_else(|| {
                WidgetPkgError::SecurityViolation("uncompressed size overflow".into())
            })?;
        if total_uncompressed > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "total uncompressed size exceeds maximum {MAX_ARCHIVE_UNCOMPRESSED_BYTES} bytes"
            )));
        }
    }

    struct CentralRecord {
        name: Vec<u8>,
        method: u16,
        crc32: u32,
        comp_size: u32,
        uncomp_size: u32,
        local_offset: u32,
    }

    let mut out = Vec::new();
    let mut records = Vec::with_capacity(entries.len());

    for (name, data) in entries {
        let crc = crc32fast::hash(data);
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(data)
            .map_err(|e| WidgetPkgError::Archive(format!("deflate encode failed: {e}")))?;
        let deflated = encoder
            .finish()
            .map_err(|e| WidgetPkgError::Archive(format!("deflate finish failed: {e}")))?;

        let (method, payload): (u16, &[u8]) = if deflated.len() < data.len() {
            (METHOD_DEFLATE, &deflated)
        } else {
            (METHOD_STORE, data.as_slice())
        };

        let local_offset = u32::try_from(out.len())
            .map_err(|_| WidgetPkgError::Archive("archive offset exceeds u32".into()))?;
        let comp_size = u32::try_from(payload.len())
            .map_err(|_| WidgetPkgError::Archive("compressed size exceeds u32".into()))?;
        let uncomp_size = u32::try_from(data.len())
            .map_err(|_| WidgetPkgError::Archive("uncompressed size exceeds u32".into()))?;
        let name_bytes = name.as_bytes().to_vec();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| WidgetPkgError::Archive("entry filename too long".into()))?;

        // Local File Header
        out.extend_from_slice(&SIG_LOCAL_FILE_HEADER.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time (deterministic 0)
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date (deterministic 0)
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_size.to_le_bytes());
        out.extend_from_slice(&uncomp_size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&name_bytes);
        out.extend_from_slice(payload);

        records.push(CentralRecord {
            name: name_bytes,
            method,
            crc32: crc,
            comp_size,
            uncomp_size,
            local_offset,
        });
    }

    let cd_offset = u32::try_from(out.len())
        .map_err(|_| WidgetPkgError::Archive("central directory offset exceeds u32".into()))?;

    for rec in &records {
        let name_len = rec.name.len() as u16;
        out.extend_from_slice(&SIG_CENTRAL_DIR_HEADER.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&rec.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&rec.crc32.to_le_bytes());
        out.extend_from_slice(&rec.comp_size.to_le_bytes());
        out.extend_from_slice(&rec.uncomp_size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk number start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        out.extend_from_slice(&rec.local_offset.to_le_bytes());
        out.extend_from_slice(&rec.name);
    }

    let cd_size = u32::try_from(out.len() - cd_offset as usize)
        .map_err(|_| WidgetPkgError::Archive("central directory size exceeds u32".into()))?;
    let entry_count = records.len() as u16;

    // End of Central Directory
    out.extend_from_slice(&SIG_END_OF_CENTRAL_DIR.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    if out.len() > MAX_ARCHIVE_COMPRESSED_BYTES {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "written archive size {} bytes exceeds maximum {MAX_ARCHIVE_COMPRESSED_BYTES} bytes",
            out.len()
        )));
    }

    Ok(out)
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    let min_pos = bytes.len().saturating_sub(65_535 + 22);
    let max_pos = bytes.len().checked_sub(22)?;
    let sig = SIG_END_OF_CENTRAL_DIR.to_le_bytes();
    (min_pos..=max_pos).rev().find(|&i| bytes[i..i + 4] == sig)
}

fn read_u16_le(bytes: &[u8], offset: usize) -> WidgetPkgResult<u16> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| WidgetPkgError::Archive("unexpected EOF reading u16".into()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> WidgetPkgResult<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| WidgetPkgError::Archive("unexpected EOF reading u32".into()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_store_and_deflate_entries() {
        let mut entries = BTreeMap::new();
        entries.insert("tiny.txt".to_string(), b"hi".to_vec()); // Store
        entries.insert(
            "assets/big.json".to_string(),
            "{\"hello\":\"sora aura widget\"}\n".repeat(100).into_bytes(), // Deflate
        );

        let zip_bytes = write_zip_archive(&entries).unwrap();
        let decoded = read_zip_archive(&zip_bytes).unwrap();
        assert_eq!(decoded, entries);
    }

    #[test]
    fn rejects_zip_slip_and_bad_paths() {
        for bad in [
            "../evil.txt",
            "a/../../evil.txt",
            "/etc/passwd",
            "\\windows\\system32",
            "C:evil.txt",
            "foo\0bar.txt",
            "dir\\file.txt",
        ] {
            assert!(
                validate_entry_path(bad).is_err(),
                "expected `{bad}` to be rejected"
            );
        }
    }

    #[test]
    fn rejects_crc32_tampering() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "manifest.toml".to_string(),
            b"id = \"test-clock\"\n".to_vec(),
        );
        let mut zip_bytes = write_zip_archive(&entries).unwrap();
        // Corrupt a byte inside the stored payload right after the 30 + 13 byte local header
        let payload_idx = 30 + "manifest.toml".len();
        zip_bytes[payload_idx] ^= 0xFF;

        let err = read_zip_archive(&zip_bytes).unwrap_err();
        assert!(matches!(err, WidgetPkgError::SecurityViolation(_)));
    }

    #[test]
    fn rejects_zip_bomb_with_forged_header_size() {
        // Compress 9 MiB of zeros (compresses to ~9 KiB) and forge uncomp_size = 100 in headers.
        let bomb_raw = vec![0u8; MAX_ARCHIVE_UNCOMPRESSED_BYTES + 1024 * 1024];
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&bomb_raw).unwrap();
        let compressed = enc.finish().unwrap();
        let crc = crc32fast::hash(&bomb_raw);
        let forged_uncomp: u32 = 100;
        let name = b"bomb.bin";

        let mut zip = Vec::new();
        // Local File Header
        zip.extend_from_slice(&SIG_LOCAL_FILE_HEADER.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&METHOD_DEFLATE.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        zip.extend_from_slice(&forged_uncomp.to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(name);
        zip.extend_from_slice(&compressed);

        let cd_offset = zip.len() as u32;
        // Central Directory Header
        zip.extend_from_slice(&SIG_CENTRAL_DIR_HEADER.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&20u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&METHOD_DEFLATE.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        zip.extend_from_slice(&forged_uncomp.to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(name);

        let cd_size = zip.len() as u32 - cd_offset;
        zip.extend_from_slice(&SIG_END_OF_CENTRAL_DIR.to_le_bytes());
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&1u16.to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());

        let err = read_zip_archive(&zip).unwrap_err();
        assert!(matches!(err, WidgetPkgError::SecurityViolation(_)));
    }

    #[test]
    fn recognizes_soraw_and_auraw_extensions() {
        assert!(is_supported_archive_path(Path::new("clock.soraw")));
        assert!(is_supported_archive_path(Path::new("clock.AURAW")));
        assert!(!is_supported_archive_path(Path::new("clock.zip")));
    }
}
