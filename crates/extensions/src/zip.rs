use crc32fast::hash as crc32;

use crate::error::ZipError;
use crate::package::{FileMap, PackagePath};

const END_SIGNATURE: u32 = 0x0605_4b50;
const END64_SIGNATURE: u32 = 0x0606_4b50;
const END64_LOCATOR_SIGNATURE: u32 = 0x0706_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
const ZIP64_EXTRA_ID: u16 = 0x0001;
const U16_SENTINEL: u16 = 0xffff;
const U32_SENTINEL: u32 = 0xffff_ffff;
const END_RECORD_BYTES: usize = 22;
const ENCRYPTED_FLAG: u16 = 0x0001;

// https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT
const STORED_METHOD: u16 = 0;
const DEFLATE_METHOD: u16 = 8;

#[must_use]
pub(crate) fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

pub(crate) fn read_zip(bytes: &[u8]) -> Result<FileMap, ZipError> {
    let directory = central_directory(bytes)?;
    let entries = parse_central_directory(bytes, &directory)?;
    let mut files = FileMap::new();
    for entry in &entries {
        if entry.name.ends_with('/') {
            continue;
        }
        let path = PackagePath::parse(&entry.name)
            .map_err(|error| ZipError::InvalidPath(entry.name.clone(), error))?;
        let data = read_entry(bytes, entry)?;
        files
            .insert(path, data)
            .map_err(|path| ZipError::DuplicatePath(path.as_str().to_owned()))?;
    }
    Ok(files)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Directory {
    offset: u64,
    size: u64,
    entries: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    flags: u16,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_offset: u64,
}

fn central_directory(bytes: &[u8]) -> Result<Directory, ZipError> {
    let end = find_end_record(bytes)?;
    let mut entries = u64::from(read_u16(bytes, end + 10)?);
    let mut size = u64::from(read_u32(bytes, end + 12)?);
    let mut offset = u64::from(read_u32(bytes, end + 16)?);
    if entries == u64::from(U16_SENTINEL)
        || size == u64::from(U32_SENTINEL)
        || offset == u64::from(U32_SENTINEL)
    {
        let locator = end.checked_sub(20).ok_or(ZipError::MissingZip64EndRecord)?;
        if read_u32(bytes, locator)? != END64_LOCATOR_SIGNATURE {
            return Err(ZipError::MissingZip64EndRecord);
        }
        let record = usize::try_from(read_u64(bytes, locator + 8)?)
            .map_err(|_| ZipError::CentralDirectoryOutOfBounds)?;
        if read_u32(bytes, record)? != END64_SIGNATURE {
            return Err(ZipError::MissingZip64EndRecord);
        }
        entries = read_u64(bytes, record + 32)?;
        size = read_u64(bytes, record + 40)?;
        offset = read_u64(bytes, record + 48)?;
    }
    Ok(Directory {
        offset,
        size,
        entries,
    })
}

fn find_end_record(bytes: &[u8]) -> Result<usize, ZipError> {
    let last = bytes
        .len()
        .checked_sub(END_RECORD_BYTES)
        .ok_or(ZipError::MissingEndOfCentralDirectory)?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    for offset in (first..=last).rev() {
        if read_u32(bytes, offset) == Ok(END_SIGNATURE) {
            return Ok(offset);
        }
    }
    Err(ZipError::MissingEndOfCentralDirectory)
}

fn parse_central_directory(bytes: &[u8], directory: &Directory) -> Result<Vec<Entry>, ZipError> {
    let start =
        usize::try_from(directory.offset).map_err(|_| ZipError::CentralDirectoryOutOfBounds)?;
    let size =
        usize::try_from(directory.size).map_err(|_| ZipError::CentralDirectoryOutOfBounds)?;
    let end = start
        .checked_add(size)
        .ok_or(ZipError::CentralDirectoryOutOfBounds)?;
    let records = bytes
        .get(start..end)
        .ok_or(ZipError::CentralDirectoryOutOfBounds)?;
    let mut offset = 0;
    let mut entries = Vec::new();
    for _ in 0..directory.entries {
        let signature = read_u32(records, offset)?;
        if signature != CENTRAL_SIGNATURE {
            return Err(ZipError::BadCentralDirectorySignature(signature));
        }
        let flags = read_u16(records, offset + 8)?;
        let method = read_u16(records, offset + 10)?;
        let crc32 = read_u32(records, offset + 16)?;
        let compressed_size = read_u32(records, offset + 20)?;
        let uncompressed_size = read_u32(records, offset + 24)?;
        let name_length = usize::from(read_u16(records, offset + 28)?);
        let extra_length = usize::from(read_u16(records, offset + 30)?);
        let comment_length = usize::from(read_u16(records, offset + 32)?);
        let local_offset = read_u32(records, offset + 42)?;
        let name_start = offset + 46;
        let name_bytes = records
            .get(name_start..name_start + name_length)
            .ok_or(ZipError::TruncatedCentralDirectory)?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| ZipError::NonUtf8Name)?
            .to_owned();
        let extra_start = name_start + name_length;
        let extra = records
            .get(extra_start..extra_start + extra_length)
            .ok_or(ZipError::TruncatedCentralDirectory)?;
        let (compressed_size, uncompressed_size, local_offset) = sizes_with_zip64(
            &name,
            extra,
            compressed_size,
            uncompressed_size,
            local_offset,
        )?;
        entries.push(Entry {
            name,
            flags,
            method,
            crc32,
            compressed_size,
            uncompressed_size,
            local_offset,
        });
        offset = extra_start + extra_length + comment_length;
    }
    Ok(entries)
}

fn sizes_with_zip64(
    name: &str,
    extra: &[u8],
    compressed: u32,
    uncompressed: u32,
    local_offset: u32,
) -> Result<(u64, u64, u64), ZipError> {
    if compressed != U32_SENTINEL && uncompressed != U32_SENTINEL && local_offset != U32_SENTINEL {
        return Ok((
            u64::from(compressed),
            u64::from(uncompressed),
            u64::from(local_offset),
        ));
    }
    let mut remaining = extra;
    while remaining.len() >= 4 {
        let id = read_u16(remaining, 0)?;
        let size = usize::from(read_u16(remaining, 2)?);
        let data = remaining
            .get(4..4 + size)
            .ok_or_else(|| ZipError::TruncatedZip64Extra(name.to_owned()))?;
        if id == ZIP64_EXTRA_ID {
            let mut offset = 0;
            let mut take_u64 = |value: u32| -> Result<u64, ZipError> {
                if value == U32_SENTINEL {
                    let read = read_u64(data, offset)
                        .map_err(|_| ZipError::TruncatedZip64Extra(name.to_owned()))?;
                    offset += 8;
                    Ok(read)
                } else {
                    Ok(u64::from(value))
                }
            };
            let uncompressed = take_u64(uncompressed)?;
            let compressed = take_u64(compressed)?;
            let local_offset = take_u64(local_offset)?;
            return Ok((compressed, uncompressed, local_offset));
        }
        remaining = &remaining[4 + size..];
    }
    Err(ZipError::TruncatedZip64Extra(name.to_owned()))
}

fn read_entry(bytes: &[u8], entry: &Entry) -> Result<Vec<u8>, ZipError> {
    if entry.flags & ENCRYPTED_FLAG != 0 {
        return Err(ZipError::Encrypted(entry.name.clone()));
    }
    let offset = usize::try_from(entry.local_offset)
        .map_err(|_| ZipError::MalformedLocalHeader(entry.name.clone()))?;
    if read_u32(bytes, offset)? != LOCAL_SIGNATURE {
        return Err(ZipError::MalformedLocalHeader(entry.name.clone()));
    }
    let name_length = usize::from(read_u16(bytes, offset + 26)?);
    let extra_length = usize::from(read_u16(bytes, offset + 28)?);
    let name_start = offset + 30;
    let local_name = bytes
        .get(name_start..name_start + name_length)
        .ok_or_else(|| ZipError::MalformedLocalHeader(entry.name.clone()))?;
    if local_name != entry.name.as_bytes() {
        return Err(ZipError::LocalNameMismatch {
            local: String::from_utf8_lossy(local_name).into_owned(),
            central: entry.name.clone(),
        });
    }
    let data_start = name_start + name_length + extra_length;
    let compressed_size = usize::try_from(entry.compressed_size)
        .map_err(|_| ZipError::MalformedLocalHeader(entry.name.clone()))?;
    let data = bytes
        .get(data_start..data_start + compressed_size)
        .ok_or_else(|| ZipError::MalformedLocalHeader(entry.name.clone()))?;
    let data = match entry.method {
        STORED_METHOD => {
            if entry.compressed_size != entry.uncompressed_size {
                return Err(ZipError::SizeMismatch {
                    path: entry.name.clone(),
                    expected: entry.uncompressed_size,
                    actual: data.len(),
                });
            }
            data.to_vec()
        }
        DEFLATE_METHOD => {
            let limit = usize::try_from(entry.uncompressed_size)
                .map_err(|_| ZipError::MalformedLocalHeader(entry.name.clone()))?;
            miniz_oxide::inflate::decompress_to_vec_with_limit(data, limit)
                .map_err(|_| ZipError::Inflate(entry.name.clone(), "invalid deflate stream"))?
        }
        method => {
            return Err(ZipError::UnsupportedCompression {
                path: entry.name.clone(),
                method,
            });
        }
    };
    if data.len() as u64 != entry.uncompressed_size {
        return Err(ZipError::SizeMismatch {
            path: entry.name.clone(),
            expected: entry.uncompressed_size,
            actual: data.len(),
        });
    }
    if crc32(&data) != entry.crc32 {
        return Err(ZipError::CrcMismatch(entry.name.clone()));
    }
    Ok(data)
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, ZipError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or(ZipError::TruncatedCentralDirectory)?;
    let mut array = [0; 2];
    array.copy_from_slice(slice);
    Ok(u16::from_le_bytes(array))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, ZipError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or(ZipError::TruncatedCentralDirectory)?;
    let mut array = [0; 4];
    array.copy_from_slice(slice);
    Ok(u32::from_le_bytes(array))
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, ZipError> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or(ZipError::TruncatedCentralDirectory)?;
    let mut array = [0; 8];
    array.copy_from_slice(slice);
    Ok(u64::from_le_bytes(array))
}

#[cfg(test)]
mod tests {
    use super::{is_zip, read_zip};
    use crate::fixture::{Content, zip};

    #[test]
    fn reads_stored_and_deflated_entries() {
        let bytes = zip(&[
            ("manifest.json", Content::Stored(br#"{"a":1}"#)),
            ("style.css", Content::Deflated(b"body { color: red }")),
        ]);
        assert!(is_zip(&bytes));
        let files = read_zip(&bytes).expect("zip");
        assert_eq!(files.get("manifest.json"), Some(br#"{"a":1}"#.as_slice()));
        assert_eq!(
            files.get("style.css"),
            Some(b"body { color: red }".as_slice())
        );
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn rejects_a_crc_mismatch() {
        let bytes = zip(&[(
            "a.js",
            Content::Custom {
                method: 0,
                data: b"hello",
                payload: b"hallo",
            },
        )]);
        assert!(read_zip(&bytes).is_err());
    }

    #[test]
    fn rejects_a_parent_escape_in_an_entry_name() {
        let bytes = zip(&[("../evil.js", Content::Stored(b"x"))]);
        assert!(read_zip(&bytes).is_err());
    }

    #[test]
    fn rejects_a_truncated_archive() {
        let bytes = zip(&[("a.js", Content::Stored(b"x"))]);
        assert!(read_zip(&bytes[..bytes.len() - 5]).is_err());
    }

    #[test]
    fn rejects_an_unsupported_compression_method() {
        let bytes = zip(&[(
            "a.js",
            Content::Custom {
                method: 12,
                data: b"x",
                payload: b"x",
            },
        )]);
        assert!(read_zip(&bytes).is_err());
    }
}
