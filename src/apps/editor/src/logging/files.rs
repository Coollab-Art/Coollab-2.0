//! The log files on disk: one per session, named after its start, rolled
//! into parts when it grows, and pruned at startup. Why this and not one
//! file or daily rotation: `204-Error Reporting.md`.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use utils::{Error, Result, ResultExt};

/// How many past sessions stay on disk. The crash prompt needs the previous
/// one and a late "it broke earlier today" report a few more; a dev who
/// relaunches thirty times a day loses yesterday with any count.
const SESSIONS_KEPT: usize = 5;
/// The cap on all of them together.
const TOTAL_BYTES_KEPT: u64 = 100 * 1024 * 1024;
/// A session rolls into a new part past this. Part 1 (the header and the
/// startup) and the last two parts are kept, so the beginning and the end of
/// a days-long installation both survive.
const PART_BYTES: u64 = 50 * 1024 * 1024;

const PREFIX: &str = "coollab-";
const EXTENSION: &str = ".log";

/// How the start time is spelled in a name, sorting by time.
const TIME_FORMAT: &str = "%Y-%m-%d_%H-%M-%S";

/// `coollab-2026-10-11_14-03-22_p1234.log`: sorts by start time, and the
/// process id keeps apart two editors started in the same second.
fn session_stem(started: chrono::DateTime<chrono::Local>, process_id: u32) -> String {
    format!("{PREFIX}{}_p{process_id}", started.format(TIME_FORMAT))
}

fn part_path(directory: &Path, stem: &str, part: u32) -> PathBuf {
    if part == 1 {
        directory.join(format!("{stem}{EXTENSION}"))
    } else {
        directory.join(format!("{stem}.part{part}{EXTENSION}"))
    }
}

/// The session a log file belongs to and which part it is, from its name.
/// Only our own names: anything else in the folder is never pruned.
fn parse_part(file_name: &str) -> Option<(String, u32)> {
    let rest = file_name.strip_prefix(PREFIX)?.strip_suffix(EXTENSION)?;
    let (stem, part) = match rest.rsplit_once(".part") {
        Some((stem, part)) => (stem, part.parse().ok()?),
        None => (rest, 1),
    };
    // Named before the process id was in the name, still ours to prune.
    let time = match stem.rsplit_once("_p") {
        Some((time, process_id)) if process_id.parse::<u32>().is_ok() => time,
        _ => stem,
    };
    chrono::NaiveDateTime::parse_from_str(time, TIME_FORMAT).ok()?;
    Some((format!("{PREFIX}{stem}"), part))
}

/// The session a log file belongs to, from its path.
fn stem_of(path: &Path) -> Option<String> {
    let (stem, _) = parse_part(path.file_name()?.to_str()?)?;
    Some(stem)
}

/// One file of a session: its part number, its path and its size.
type Part = (u32, PathBuf, u64);

/// Every session in `directory`, oldest first, each with its parts in
/// order.
fn sessions(directory: &Path) -> Result<BTreeMap<String, Vec<Part>>> {
    let entries = std::fs::read_dir(directory)
        .with_context(|| format!("could not list the log folder '{}'", directory.display()))?;
    let mut sessions: BTreeMap<String, Vec<Part>> = BTreeMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some((stem, part)) = name.to_str().and_then(parse_part) else {
            continue;
        };
        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        sessions
            .entry(stem)
            .or_default()
            .push((part, entry.path(), size));
    }
    for parts in sessions.values_mut() {
        parts.sort();
    }
    Ok(sessions)
}

/// Every part of the session `first_part` starts, in order.
pub fn parts_of(first_part: &Path) -> Vec<PathBuf> {
    let parts = first_part
        .parent()
        .and_then(|directory| sessions(directory).ok())
        .and_then(|mut sessions| sessions.remove(&stem_of(first_part)?));
    match parts {
        Some(parts) => parts.into_iter().map(|(_, path, _)| path).collect(),
        None => vec![first_part.to_owned()],
    }
}

/// Deletes the oldest sessions past [`SESSIONS_KEPT`] and
/// [`TOTAL_BYTES_KEPT`], the newest always kept whatever its size: it is the
/// one the crash prompt and an "it just broke" report need. An `exempt`
/// session is never deleted: one whose crash is unanswered, so quick
/// relaunches can't push out the one log that matters, and another editor's
/// that is still writing it. A file that can't be deleted is skipped, and
/// returned as a warning: the rest is still pruned.
pub fn prune(directory: &Path, exempt: &[PathBuf]) -> Result<Vec<Error>> {
    let exempt: Vec<String> = exempt.iter().filter_map(|log| stem_of(log)).collect();
    let mut warnings = Vec::new();
    let mut kept = 0;
    let mut bytes = 0;
    for (stem, parts) in sessions(directory)?.into_iter().rev() {
        if exempt.contains(&stem) {
            continue;
        }
        kept += 1;
        bytes += parts.iter().map(|(_, _, size)| size).sum::<u64>();
        if kept == 1 || (kept <= SESSIONS_KEPT && bytes <= TOTAL_BYTES_KEPT) {
            continue;
        }
        for (_, part, _) in parts {
            if let Err(error) = std::fs::remove_file(&part) {
                warnings.push(
                    Error::from(error)
                        .context(format!("could not delete the old log '{}'", part.display()))
                        .fix("close whatever has it open, or delete it by hand"),
                );
            }
        }
    }
    Ok(warnings)
}

/// The session's file, rolling into a new part past [`PART_BYTES`].
pub struct SizeRollingWriter {
    directory: PathBuf,
    stem: String,
    part: u32,
    file: File,
    written: u64,
}

impl SizeRollingWriter {
    pub fn start(
        directory: &Path,
        started: chrono::DateTime<chrono::Local>,
        process_id: u32,
    ) -> Result<Self> {
        let stem = session_stem(started, process_id);
        let file = create(&part_path(directory, &stem, 1))?;
        Ok(Self {
            directory: directory.to_owned(),
            stem,
            part: 1,
            file,
            written: 0,
        })
    }

    pub fn first_part(&self) -> PathBuf {
        part_path(&self.directory, &self.stem, 1)
    }

    fn roll(&mut self) -> std::io::Result<()> {
        self.file.flush()?;
        // Numbered only once it exists: a part that could not be created is
        // tried again at the next line, under the same number.
        let next = self.part + 1;
        self.file = File::create(part_path(&self.directory, &self.stem, next))?;
        self.part = next;
        self.written = 0;
        // Part 1 and the last two parts stay.
        for stale in 2..self.part.saturating_sub(1) {
            // Already gone, or never there: either way not ours to worry
            // about while logging.
            let _ = std::fs::remove_file(part_path(&self.directory, &self.stem, stale));
        }
        Ok(())
    }
}

/// A new file, never an existing one: another session's log is not ours to
/// truncate.
fn create(path: &Path) -> Result<File> {
    File::create_new(path)
        .with_context(|| format!("could not create the log file '{}'", path.display()))
}

impl Write for SizeRollingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written > 0 && self.written + buf.len() as u64 > PART_BYTES {
            // A part that can't be created loses no line: it goes on in the
            // current part, which overshoots instead.
            let _ = self.roll();
        }
        let written = self.file.write(buf)?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const MB: u64 = 1024 * 1024;

    fn touch(directory: &Path, name: &str, bytes: u64) {
        File::create(directory.join(name))
            .unwrap()
            .set_len(bytes)
            .unwrap();
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn started() -> chrono::DateTime<chrono::Local> {
        chrono::Local
            .with_ymd_and_hms(2026, 10, 11, 14, 3, 22)
            .unwrap()
    }

    #[test]
    fn parts_are_recognized_by_name() {
        assert_eq!(
            parse_part("coollab-2026-10-11_14-03-22_p12.log"),
            Some(("coollab-2026-10-11_14-03-22_p12".to_owned(), 1))
        );
        assert_eq!(
            parse_part("coollab-2026-10-11_14-03-22_p12.part3.log"),
            Some(("coollab-2026-10-11_14-03-22_p12".to_owned(), 3))
        );
        assert_eq!(parse_part("unanswered-crash"), None);
        assert_eq!(parse_part("notes.log"), None);
        // Close to ours, but not ours: never pruned.
        assert_eq!(parse_part("coollab-notes.log"), None);
        assert_eq!(
            parse_part("coollab-2026-10-11_14-03-22.log"),
            Some(("coollab-2026-10-11_14-03-22".to_owned(), 1))
        );
    }

    #[test]
    fn pruning_keeps_the_newest_sessions_and_the_exempt_ones() {
        let directory = tempfile::tempdir().unwrap();
        for day in 1..=8 {
            touch(
                directory.path(),
                &format!("coollab-2026-10-0{day}_10-00-00_p1.log"),
                10,
            );
        }
        touch(
            directory.path(),
            "coollab-2026-10-02_10-00-00_p1.part2.log",
            10,
        );
        touch(directory.path(), "unanswered-crash", 1);
        let exempt = directory.path().join("coollab-2026-10-02_10-00-00_p1.log");
        assert!(prune(directory.path(), &[exempt]).unwrap().is_empty());
        assert_eq!(
            names(directory.path()),
            [
                "coollab-2026-10-02_10-00-00_p1.log",
                "coollab-2026-10-02_10-00-00_p1.part2.log",
                "coollab-2026-10-04_10-00-00_p1.log",
                "coollab-2026-10-05_10-00-00_p1.log",
                "coollab-2026-10-06_10-00-00_p1.log",
                "coollab-2026-10-07_10-00-00_p1.log",
                "coollab-2026-10-08_10-00-00_p1.log",
                "unanswered-crash",
            ]
        );
    }

    #[test]
    fn pruning_respects_the_size_cap() {
        let directory = tempfile::tempdir().unwrap();
        // Three sessions of 40 MB: the third would pass 100 MB.
        for day in 1..=3 {
            touch(
                directory.path(),
                &format!("coollab-2026-10-0{day}_10-00-00_p1.log"),
                40 * MB,
            );
        }
        prune(directory.path(), &[]).unwrap();
        assert_eq!(
            names(directory.path()),
            [
                "coollab-2026-10-02_10-00-00_p1.log",
                "coollab-2026-10-03_10-00-00_p1.log",
            ]
        );
    }

    /// A days-long session is over the cap on its own: it is still the one
    /// a report needs.
    #[test]
    fn pruning_always_keeps_the_newest_session() {
        let directory = tempfile::tempdir().unwrap();
        touch(directory.path(), "coollab-2026-10-01_10-00-00_p1.log", MB);
        for part in ["", ".part4", ".part5"] {
            touch(
                directory.path(),
                &format!("coollab-2026-10-02_10-00-00_p1{part}.log"),
                50 * MB,
            );
        }
        prune(directory.path(), &[]).unwrap();
        assert_eq!(
            names(directory.path()),
            [
                "coollab-2026-10-02_10-00-00_p1.log",
                "coollab-2026-10-02_10-00-00_p1.part4.log",
                "coollab-2026-10-02_10-00-00_p1.part5.log",
            ]
        );
    }

    /// A log that can't be deleted (one another program holds open, on
    /// Windows) is skipped and said so; the others are still pruned.
    #[test]
    fn a_log_that_cannot_be_deleted_does_not_stop_the_pruning() {
        let directory = tempfile::tempdir().unwrap();
        // A folder by a log's name: `remove_file` refuses it on every OS.
        std::fs::create_dir(directory.path().join("coollab-2026-10-01_10-00-00_p1.log")).unwrap();
        for day in 2..=7 {
            touch(
                directory.path(),
                &format!("coollab-2026-10-0{day}_10-00-00_p1.log"),
                10,
            );
        }
        let warnings = prune(directory.path(), &[]).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(
            !directory
                .path()
                .join("coollab-2026-10-02_10-00-00_p1.log")
                .exists()
        );
    }

    #[test]
    fn a_session_never_truncates_another_started_the_same_second() {
        let directory = tempfile::tempdir().unwrap();
        let mut first = SizeRollingWriter::start(directory.path(), started(), 1).unwrap();
        first.write_all(b"first").unwrap();
        let mut second = SizeRollingWriter::start(directory.path(), started(), 2).unwrap();
        second.write_all(b"second").unwrap();
        assert_ne!(first.first_part(), second.first_part());
        assert_eq!(std::fs::read(first.first_part()).unwrap(), b"first");
        assert!(SizeRollingWriter::start(directory.path(), started(), 1).is_err());
    }

    #[test]
    fn a_session_rolls_into_parts_and_keeps_the_first_and_the_last_two() {
        let directory = tempfile::tempdir().unwrap();
        let mut writer = SizeRollingWriter::start(directory.path(), started(), 7).unwrap();
        // Each write is a "line" of PART_BYTES / 2 + 1: two never fit in one part.
        let line = vec![b'x'; (PART_BYTES / 2 + 1) as usize];
        for _ in 0..5 {
            writer.write_all(&line).unwrap();
        }
        assert_eq!(
            names(directory.path()),
            [
                "coollab-2026-10-11_14-03-22_p7.log",
                "coollab-2026-10-11_14-03-22_p7.part4.log",
                "coollab-2026-10-11_14-03-22_p7.part5.log",
            ]
        );
        assert_eq!(parts_of(&writer.first_part()).len(), 3);
    }

    /// The next part can't be created: the line still lands, in the current
    /// part, and the part numbers stay in step with the files.
    #[test]
    fn a_roll_that_fails_loses_no_line_and_no_part_number() {
        let directory = tempfile::tempdir().unwrap();
        let mut writer = SizeRollingWriter::start(directory.path(), started(), 7).unwrap();
        let blocker = directory
            .path()
            .join("coollab-2026-10-11_14-03-22_p7.part2.log");
        std::fs::create_dir(&blocker).unwrap();
        let line = vec![b'x'; (PART_BYTES / 2 + 1) as usize];
        writer.write_all(&line).unwrap();
        writer.write_all(&line).unwrap();
        assert_eq!(writer.part, 1);
        std::fs::remove_dir(&blocker).unwrap();
        writer.write_all(&line).unwrap();
        assert_eq!(writer.part, 2);
        assert!(blocker.is_file());
    }
}
