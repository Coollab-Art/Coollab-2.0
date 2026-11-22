//! A report's parts made to fit the endpoint: gzipped and base64'd, a
//! days-long session's log its middle cut, the project's folder zipped.

use super::ProjectFiles;
use base64::Engine;
use std::io::Write;
use std::path::Path;
use utils::{Result, ResultExt};

/// The most a report's compressed log may weigh: with a performance
/// report's (`MAX_COMPRESSED_BUNDLE_BYTES`), base64's third and room for the
/// project, it fits the endpoint's 25 MB.
pub(super) const MAX_COMPRESSED_LOG_BYTES: usize = 3 * 1024 * 1024;
/// A log over this, uncompressed, keeps its beginning (the header, the
/// startup) and its end, the middle cut. Text compresses about tenfold.
const LOG_BYTES_KEPT: usize = 24 * 1024 * 1024;
const LOG_HEAD_BYTES: usize = 2 * 1024 * 1024;

/// The log, gzipped then base64'd, cut to `max_compressed_bytes`: its
/// beginning and its end are kept, the middle of a days-long session goes.
pub(super) fn gzip_log(log: &str, max_compressed_bytes: usize) -> Result<String> {
    let mut kept = cut_middle(log, LOG_BYTES_KEPT);
    let mut compressed = gzip(&kept).context("compressing the log")?;
    if compressed.len() > max_compressed_bytes {
        let ratio = compressed.len() / kept.len().max(1) + 1;
        kept = cut_middle(&kept, max_compressed_bytes / ratio.max(1));
        compressed = gzip(&kept).context("compressing the log")?;
    }
    Ok(base64(&compressed))
}

pub(super) fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `files` as a .zip, by their path: a project folder sent as one part.
pub(super) fn zip(files: &ProjectFiles) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, bytes) in files {
        add_to_zip(&mut zip, &zip_name(path), bytes)?;
    }
    Ok(zip
        .finish()
        .internal_context("could not finish the project's .zip")?
        .into_inner())
}

/// Adds `bytes` to `zip` as `name`.
pub(super) fn add_to_zip<W: std::io::Write + std::io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    name: &str,
    bytes: &[u8],
) -> Result<()> {
    zip.start_file(name, zip::write::SimpleFileOptions::default())
        .internal_context("could not add a file to a .zip")?;
    zip.write_all(bytes)
        .with_internal_context(|| format!("could not write '{name}' into a .zip"))
}

/// `path` as a .zip names it: `/` between its parts, whatever the platform.
pub(super) fn zip_name(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn gzip(text: &str) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(text.as_bytes())
        .internal_context("gzip could not compress")?;
    encoder.finish().internal_context("gzip could not compress")
}

/// `text` if it is at most `max_bytes`, else its first `LOG_HEAD_BYTES` (or
/// a third, for a small `max_bytes`) and its end, with a line saying what
/// was cut. Cuts fall on line ends.
fn cut_middle(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let head_bytes = LOG_HEAD_BYTES.min(max_bytes / 3);
    let tail_bytes = max_bytes - head_bytes;
    let head_end = line_end_before(text, head_bytes);
    let tail_start = line_end_before(text, text.len() - tail_bytes);
    let cut_lines = text[head_end..tail_start].lines().count();
    format!(
        // `head_end` is a line start: the marker gets a line of its own.
        "{}[... {cut_lines} lines cut to fit the report ...]\n{}",
        &text[..head_end],
        &text[tail_start..]
    )
}

/// The end of the last whole line before `index`, or 0.
fn line_end_before(text: &str, index: usize) -> usize {
    let index = (0..=index.min(text.len()))
        .rev()
        .find(|index| text.is_char_boundary(*index))
        .unwrap_or(0);
    text[..index].rfind('\n').map_or(0, |newline| newline + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_log_keeps_its_beginning_and_its_end() {
        let lines: String = (0..10_000).map(|line| format!("line {line}\n")).collect();
        let cut = cut_middle(&lines, 4_000);
        assert!(cut.len() <= 4_000 + 100, "{}", cut.len());
        assert!(cut.starts_with("line 0\n"));
        assert!(cut.ends_with("line 9999\n"));
        assert!(cut.contains("lines cut"));
        // Whole lines on both sides of the cut.
        assert!(
            cut.lines()
                .all(|line| line.starts_with("line ") || line.contains("cut"))
        );
    }

    #[test]
    fn a_short_log_is_sent_whole() {
        assert_eq!(cut_middle("a\nb\n", 100), "a\nb\n");
    }
}
