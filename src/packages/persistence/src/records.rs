//! Append-only files of records: each one `[length: u32][checksum: u64][bytes]`,
//! little-endian, the checksum being `utils::stable_hash_of_bytes` of the
//! bytes. Appending never rewrites what is there, so a crash mid-write can
//! only tear the last record - which reading tells apart from damage in the
//! middle of the file. The project's sync segments are these
//! (`207-Project Document and Sync.md`).

use std::path::Path;
use utils::{Result, user_error};

const HEADER_LENGTH: usize = 4 + 8;

/// What a records file holds.
#[derive(Debug, Default, PartialEq)]
pub struct Records {
    pub records: Vec<Vec<u8>>,
    /// The file ends with a record cut short, or whose bytes do not match
    /// their checksum: a write the process did not live to finish. Left out
    /// of `records`.
    pub torn_tail: bool,
}

/// Reads the records in `bytes`, read from `path`. A record that is damaged
/// with others after it is not a write cut short but a damaged file: an
/// error.
pub fn parse_records(bytes: &[u8], path: &Path) -> Result<Records> {
    let mut parsed = Records::default();
    let mut rest = bytes;
    while !rest.is_empty() {
        let Some((length, checksum)) = header(rest) else {
            parsed.torn_tail = true;
            break;
        };
        let end = HEADER_LENGTH + length;
        let Some(record) = rest.get(HEADER_LENGTH..end) else {
            parsed.torn_tail = true;
            break;
        };
        if utils::stable_hash_of_bytes(record) != checksum {
            if end == rest.len() {
                parsed.torn_tail = true;
                break;
            }
            return Err(user_error!(
                "'{}' is damaged: its record at byte {} does not match its checksum",
                path.display(),
                bytes.len() - rest.len()
            ));
        }
        parsed.records.push(record.to_vec());
        rest = &rest[end..];
    }
    Ok(parsed)
}

/// `bytes` framed as a record.
pub fn encode_record(bytes: &[u8]) -> Result<Vec<u8>> {
    let length = u32::try_from(bytes.len())
        .map_err(|_| utils::internal_error!("a record of {} bytes is too long", bytes.len()))?;
    let mut framed = Vec::with_capacity(HEADER_LENGTH + bytes.len());
    framed.extend_from_slice(&length.to_le_bytes());
    framed.extend_from_slice(&utils::stable_hash_of_bytes(bytes).to_le_bytes());
    framed.extend_from_slice(bytes);
    Ok(framed)
}

fn header(bytes: &[u8]) -> Option<(usize, u64)> {
    let length = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
    let checksum = u64::from_le_bytes(bytes.get(4..HEADER_LENGTH)?.try_into().ok()?);
    Some((length as usize, checksum))
}

/// Adds a record at the end of the file at `path`, creating it and its
/// folder if needed, and waits for it to be on the disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn append_record(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use utils::ResultExt;
    let framed = encode_record(bytes)?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("could not create the folder '{}'", folder.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("could not open '{}'", path.display()))?;
    file.write_all(&framed)
        .and_then(|()| file.sync_data())
        .with_context(|| format!("could not write to '{}'", path.display()))
}

/// The records of the file at `path`; none when there is no file.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_records(path: &Path) -> Result<Records> {
    match utils::read_file(path)? {
        Some(bytes) => parse_records(&bytes, path),
        None => Ok(Records::default()),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn append_record(_path: &Path, _bytes: &[u8]) -> Result<()> {
    Err(utils::unsupported_in_browser!("Saving a project"))
}

#[cfg(target_arch = "wasm32")]
pub fn read_records(_path: &Path) -> Result<Records> {
    Err(utils::unsupported_in_browser!("Opening a project"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_of(records: &[&[u8]]) -> Vec<u8> {
        records
            .iter()
            .flat_map(|record| encode_record(record).unwrap())
            .collect()
    }

    #[test]
    fn appended_records_read_back_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("sync").join("0.segment");
        for record in [&b"first"[..], b"", b"third"] {
            append_record(&path, record).unwrap();
        }
        assert_eq!(
            read_records(&path).unwrap(),
            Records {
                records: vec![b"first".to_vec(), Vec::new(), b"third".to_vec()],
                torn_tail: false,
            }
        );
    }

    /// Wherever the write stopped - in the header, in the bytes - the
    /// records before it read, and the tail is reported torn.
    #[test]
    fn a_record_cut_short_anywhere_is_a_torn_tail() {
        let whole = file_of(&[b"kept", b"cut short"]);
        let second_starts = HEADER_LENGTH + 4;
        for cut in second_starts + 1..whole.len() {
            let parsed = parse_records(&whole[..cut], Path::new("segment")).unwrap();
            assert_eq!(parsed.records, vec![b"kept".to_vec()], "cut at {cut}");
            assert!(parsed.torn_tail, "cut at {cut}");
        }
    }

    /// The last record's bytes written but not all of them flushed: its
    /// length is right, its contents are not.
    #[test]
    fn a_last_record_failing_its_checksum_is_a_torn_tail() {
        let mut file = file_of(&[b"kept", b"garbled"]);
        let last = file.len() - 1;
        file[last] ^= 0xFF;
        let parsed = parse_records(&file, Path::new("segment")).unwrap();
        assert_eq!(parsed.records, vec![b"kept".to_vec()]);
        assert!(parsed.torn_tail);
    }

    #[test]
    fn a_record_failing_its_checksum_in_the_middle_is_damage() {
        let mut file = file_of(&[b"damaged", b"after"]);
        file[HEADER_LENGTH] ^= 0xFF;
        let error = parse_records(&file, Path::new("segment")).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }
}
