//! Reading entries out of a .docx, which is a ZIP archive.
//!
//! The Electron app reads the archive with JSZip, which reports an entry by
//! its exact name and inflates method 0 (stored) and 8 (deflated) entries;
//! this does the same from the central directory, with no dependency.

use std::collections::HashMap;

use super::docx_inflate::inflate;

struct Entry {
    method: u16,
    compressed_size: u64,
    data_offset: u64,
}

/// The entries of one archive, by name (a repeated name keeps the last, as
/// an object keyed by name would).
pub(crate) struct Zip {
    data: Vec<u8>,
    entries: HashMap<String, Entry>,
}

const EOCD_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CENTRAL_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LOCAL_SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];

impl Zip {
    /// Opens an archive, reading its central directory.
    pub(crate) fn open(data: Vec<u8>) -> Result<Zip, ()> {
        let eocd = find_eocd(&data)?;
        let disk = u16_at(&data, eocd + 4)?;
        let central_disk = u16_at(&data, eocd + 6)?;
        if disk != 0 || central_disk != 0 {
            return Err(());
        }
        let count = u16_at(&data, eocd + 10)? as usize;
        let central_size = u32_at(&data, eocd + 12)? as usize;
        let central_offset = u32_at(&data, eocd + 16)? as usize;
        if central_offset + central_size > data.len() {
            return Err(());
        }
        let mut entries = HashMap::new();
        let mut cursor = central_offset;
        for _ in 0..count {
            if bytes_at(&data, cursor, 4)? != CENTRAL_SIGNATURE {
                return Err(());
            }
            let flags = u16_at(&data, cursor + 8)?;
            let method = u16_at(&data, cursor + 10)?;
            let compressed_size = u32_at(&data, cursor + 20)? as u64;
            let name_len = u16_at(&data, cursor + 28)? as usize;
            let extra_len = u16_at(&data, cursor + 30)? as usize;
            let comment_len = u16_at(&data, cursor + 32)? as usize;
            let local_offset = u32_at(&data, cursor + 42)? as u64;
            let name_bytes = bytes_at(&data, cursor + 46, name_len)?;
            let name = String::from_utf8_lossy(name_bytes).into_owned();
            cursor += 46 + name_len + extra_len + comment_len;
            if cursor > central_offset + central_size {
                return Err(());
            }
            // A streamed entry leaves its sizes in a data descriptor; the
            // central directory still has them, except in a zip64 archive,
            // which a .docx is not.
            if compressed_size == 0xFFFF_FFFF || local_offset == 0xFFFF_FFFF {
                return Err(());
            }
            let local = local_offset as usize;
            if bytes_at(&data, local, 4)? != LOCAL_SIGNATURE {
                return Err(());
            }
            let local_flags = u16_at(&data, local + 6)?;
            let local_name_len = u16_at(&data, local + 26)? as usize;
            let local_extra_len = u16_at(&data, local + 28)? as usize;
            if (flags & 0x1) != 0 || (local_flags & 0x1) != 0 {
                // Encrypted entries cannot be read without a key; a resume
                // would never have one.
                return Err(());
            }
            let data_offset = (local + 30 + local_name_len + local_extra_len) as u64;
            if data_offset + compressed_size > data.len() as u64 {
                return Err(());
            }
            entries.insert(
                name,
                Entry {
                    method,
                    compressed_size,
                    data_offset,
                },
            );
        }
        Ok(Zip { data, entries })
    }

    /// Whether the archive has an entry with exactly this name.
    pub(crate) fn exists(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// The bytes of one entry, inflated if it has to be.
    pub(crate) fn read(&self, name: &str) -> Result<Vec<u8>, ()> {
        let entry = self.entries.get(name).ok_or(())?;
        let start = entry.data_offset as usize;
        let end = start + entry.compressed_size as usize;
        let compressed = &self.data[start..end];
        match entry.method {
            0 => Ok(compressed.to_vec()),
            8 => inflate(compressed),
            _ => Err(()),
        }
    }

    /// The names in the archive, in central directory order.
    pub(crate) fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.entries.keys().cloned().collect();
        // A HashMap has no order of its own; the caller sorts when the order
        // matters (page headers are read in name order).
        names.sort();
        names
    }
}

/// The end-of-central-directory record, searched for from the end the way
/// every ZIP reader does (the record may be followed by a comment).
fn find_eocd(data: &[u8]) -> Result<usize, ()> {
    if data.len() < 22 {
        return Err(());
    }
    let earliest = data.len().saturating_sub(22 + 65_535);
    let mut i = data.len() - 22;
    loop {
        if data[i..i + 4] == EOCD_SIGNATURE {
            return Ok(i);
        }
        if i == earliest {
            return Err(());
        }
        i -= 1;
    }
}

fn bytes_at(data: &[u8], offset: usize, len: usize) -> Result<&[u8], ()> {
    data.get(offset..offset + len).ok_or(())
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16, ()> {
    let bytes = bytes_at(data, offset, 2)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, ()> {
    let bytes = bytes_at(data, offset, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}
