//! A measurement of how a sync client carries a project folder between two
//! sessions, before the shared-folder protocol picks its timings
//! (`207-Project Document and Sync.md`, phase 6). Each probe writes like a
//! session would - records appended to one segment, and the same records as
//! a new small file every few seconds, to compare the two; a heartbeat
//! rewritten; a file created then the previous one deleted - and watches its
//! copy of the
//! folder for the other probes' files arriving, through the same
//! `persistence` and `foldwatch` code the protocol will use. What it saw goes
//! to `report.json` in its own folder, rewritten every minute.
// TODO(Multi-User) remove once the protocol's timings are chosen, unless
// re-running it per sync client proves useful.

use crate::random::random_id;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Result, ResultExt, foldwatch};

const TICK: Duration = Duration::from_millis(200);
const RECORD_EVERY_IN_MILLISECONDS: u64 = 1_000;
const HEARTBEAT_EVERY_IN_MILLISECONDS: u64 = 5_000;
const MARKER_EVERY_IN_MILLISECONDS: u64 = 10_000;
/// How often the records written since are put in a file of their own.
const CHUNK_EVERY_IN_MILLISECONDS: u64 = 10_000;
const POLL_EVERY_IN_MILLISECONDS: u64 = 2_000;
const REPORT_EVERY_IN_MILLISECONDS: u64 = 60_000;
/// The record sizes, in turn: commands, and now and then a paste.
const PAYLOAD_SIZES_IN_BYTES: [usize; 10] = [100, 100, 100, 100, 100, 100, 100, 100, 100, 10_000];

const SEGMENT: &str = "records.segment";
const CHUNK_PREFIX: &str = "chunk-";
const HEARTBEAT: &str = "heartbeat.json5";
const MARKER_EXTENSION: &str = "marker";

/// One session's probe of the folder `folder`, for `minutes`.
#[derive(Debug)]
pub struct ProbeSync {
    pub folder: PathBuf,
    pub minutes: f32,
}

/// What a record and a heartbeat carry: when they were written.
#[derive(Serialize, Deserialize)]
struct Stamp {
    sequence: u64,
    written_at_in_milliseconds: u64,
}

impl Task for ProbeSync {
    type Output = ();

    fn name(&self) -> String {
        format!("Probe the sync of '{}'", self.folder.display())
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::ProgressBar
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let mut probe = task
            .blocking({
                let folder = self.folder.clone();
                move || Probe::start(folder)
            })
            .await??;
        let ticks = (self.minutes * 60.0 / TICK.as_secs_f32()).ceil() as u64;
        task.progress().set_total(ticks);
        for _ in 0..ticks {
            probe = task
                .blocking(move || {
                    probe.tick();
                    probe
                })
                .await?;
            task.progress().advance(1);
            task.sleep(TICK).await;
        }
        task.blocking(move || probe.write_report()).await?
    }
}

/// A probe running: what it wrote, and what it saw of the others.
struct Probe {
    folder: PathBuf,
    session: String,
    started_at: u64,
    watcher: foldwatch::Watcher,
    /// Set while this probe polls, so a change reported meanwhile is counted
    /// as the poll's rather than the native watcher's.
    polling: Arc<AtomicBool>,
    native_changes: Arc<AtomicU64>,
    polled_changes: Arc<AtomicU64>,
    written: Written,
    /// The records written since the last chunk.
    pending_chunk: Vec<Vec<u8>>,
    peers: BTreeMap<String, Peer>,
    /// Files that are no probe's: a sync client's conflicted copies.
    unexpected_files: Vec<String>,
    last: Due,
}

#[derive(Default)]
struct Due {
    record: u64,
    heartbeat: u64,
    marker: u64,
    chunk: u64,
    poll: u64,
    report: u64,
}

#[derive(Default, Serialize)]
struct Written {
    records: u64,
    heartbeats: u64,
    markers: u64,
    chunks: u64,
    /// Writes the OS refused: a file the sync client held, say.
    failures: Vec<String>,
    longest_record_write_in_milliseconds: u64,
}

/// What a probe saw of another one.
#[derive(Default, Serialize)]
struct Peer {
    /// The records as appended to one segment.
    appended: Stream,
    /// The same records, as a new file every few seconds.
    chunked: Stream,
    read_failures: Vec<String>,
    heartbeats_seen: u64,
    heartbeat_delays_in_milliseconds: Vec<u64>,
    heartbeats_unreadable: u64,
    heartbeats_missing: u64,
    markers_created_seen: u64,
    /// A marker seen deleted before the next one was seen created: the folder
    /// held neither for a while.
    deletions_before_creations: u64,
    longest_gap_in_milliseconds: u64,
    #[serde(skip)]
    markers_seen: BTreeMap<u64, MarkerSeen>,
}

/// One way records reached a probe.
#[derive(Default, Serialize)]
struct Stream {
    records_seen: u64,
    /// From written to readable.
    delays_in_milliseconds: Vec<u64>,
    /// Seen after one written later.
    records_out_of_order: u64,
    torn_tails: u64,
    longest_torn_in_milliseconds: u64,
    #[serde(skip)]
    torn_since: Option<u64>,
    #[serde(skip)]
    seen: BTreeSet<u64>,
}

#[derive(Clone, Copy)]
enum MarkerSeen {
    Created,
    /// When it was seen deleted with the next one not seen yet.
    DeletedFirst(u64),
    Deleted,
}

impl Probe {
    fn start(folder: PathBuf) -> Result<Self> {
        let session = random_id()?;
        let own = folder.join(&session);
        std::fs::create_dir_all(&own)
            .with_context(|| format!("could not create '{}'", own.display()))?;
        let watcher = foldwatch::Watcher::new([&folder], ["segment", "json5", MARKER_EXTENSION])
            .context("could not watch the folder")?;
        let polling = Arc::new(AtomicBool::new(false));
        let (native_changes, polled_changes) =
            (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        watcher.set_on_change({
            let (polling, native, polled) = (
                polling.clone(),
                native_changes.clone(),
                polled_changes.clone(),
            );
            move || {
                let counter = if polling.load(Ordering::Relaxed) {
                    &polled
                } else {
                    &native
                };
                counter.fetch_add(1, Ordering::Relaxed);
            }
        });
        // The files already there are no news.
        let _ = watcher.take_events();
        native_changes.store(0, Ordering::Relaxed);
        Ok(Self {
            folder,
            session,
            started_at: now_in_milliseconds(),
            watcher,
            polling,
            native_changes,
            polled_changes,
            written: Written::default(),
            pending_chunk: Vec::new(),
            peers: BTreeMap::new(),
            unexpected_files: Vec::new(),
            last: Due::default(),
        })
    }

    fn own(&self) -> PathBuf {
        self.folder.join(&self.session)
    }

    fn tick(&mut self) {
        let now = now_in_milliseconds();
        let due = |last: &mut u64, every: u64| {
            let is_due = now.saturating_sub(*last) >= every;
            if is_due {
                *last = now;
            }
            is_due
        };
        if due(&mut self.last.record, RECORD_EVERY_IN_MILLISECONDS) {
            self.write_record(now);
        }
        if due(&mut self.last.heartbeat, HEARTBEAT_EVERY_IN_MILLISECONDS) {
            self.write_heartbeat(now);
        }
        if due(&mut self.last.marker, MARKER_EVERY_IN_MILLISECONDS) {
            self.move_marker();
        }
        if due(&mut self.last.chunk, CHUNK_EVERY_IN_MILLISECONDS) {
            self.write_chunk();
        }
        if due(&mut self.last.poll, POLL_EVERY_IN_MILLISECONDS) {
            self.polling.store(true, Ordering::Relaxed);
            if let Err(error) = self.watcher.poll() {
                self.written.failures.push(format!("poll: {error}"));
            }
            self.polling.store(false, Ordering::Relaxed);
        }
        self.read_changes(now);
        if due(&mut self.last.report, REPORT_EVERY_IN_MILLISECONDS)
            && let Err(error) = self.write_report()
        {
            self.written.failures.push(format!("report: {error:?}"));
        }
    }

    fn write_record(&mut self, now: u64) {
        let size = payload_size(self.written.records);
        let stamp = Stamp {
            sequence: self.written.records,
            written_at_in_milliseconds: now,
        };
        let mut bytes = serde_json::to_vec(&stamp).unwrap_or_default();
        bytes.push(b'\n');
        bytes.resize(bytes.len() + size, b'.');
        match persistence::append_record(&self.own().join(SEGMENT), &bytes) {
            Ok(()) => self.written.records += 1,
            Err(error) => self.written.failures.push(format!("record: {error:?}")),
        }
        self.pending_chunk.push(bytes);
        self.written.longest_record_write_in_milliseconds = self
            .written
            .longest_record_write_in_milliseconds
            .max(now_in_milliseconds() - now);
    }

    fn write_heartbeat(&mut self, now: u64) {
        let stamp = Stamp {
            sequence: self.written.heartbeats,
            written_at_in_milliseconds: now,
        };
        let bytes = serde_json::to_vec(&stamp).unwrap_or_default();
        match utils::write_atomically(&self.own().join(HEARTBEAT), &bytes) {
            Ok(()) => self.written.heartbeats += 1,
            Err(error) => self.written.failures.push(format!("heartbeat: {error:?}")),
        }
    }

    /// The records written since the last chunk, in a file of their own,
    /// written whole.
    fn write_chunk(&mut self) {
        if self.pending_chunk.is_empty() {
            return;
        }
        let encoded: Result<Vec<Vec<u8>>> = self
            .pending_chunk
            .drain(..)
            .map(|record| persistence::encode_record(&record))
            .collect();
        let bytes = match encoded {
            Ok(records) => records.concat(),
            Err(error) => {
                self.written.failures.push(format!("chunk: {error:?}"));
                return;
            }
        };
        let path = self
            .own()
            .join(format!("{CHUNK_PREFIX}{}.segment", self.written.chunks));
        match utils::write_atomically(&path, &bytes) {
            Ok(()) => self.written.chunks += 1,
            Err(error) => self.written.failures.push(format!("chunk: {error:?}")),
        }
    }

    /// Creates the next marker, then deletes the previous one: what a
    /// consolidation does with a snapshot and the segments it covers.
    fn move_marker(&mut self) {
        let marker = |number: u64| {
            self.own()
                .join(format!("marker-{number}.{MARKER_EXTENSION}"))
        };
        let number = self.written.markers;
        if let Err(error) = std::fs::write(marker(number), b"") {
            self.written.failures.push(format!("marker: {error}"));
            return;
        }
        if number > 0
            && let Err(error) = std::fs::remove_file(marker(number - 1))
        {
            self.written
                .failures
                .push(format!("marker removal: {error}"));
        }
        self.written.markers += 1;
    }

    fn read_changes(&mut self, now: u64) {
        let (events, errors) = self.watcher.take_events();
        for error in errors {
            self.written.failures.push(format!("watch: {error:?}"));
        }
        for (path, event) in events {
            let Some(session) = session_of(&self.folder, &path) else {
                continue;
            };
            if session == self.session {
                continue;
            }
            let name = utils::display_filename(&path);
            let peer = self.peers.entry(session).or_default();
            if name == SEGMENT {
                peer.read_segment(&path, now, false);
            } else if name.starts_with(CHUNK_PREFIX) {
                peer.read_segment(&path, now, true);
            } else if name == HEARTBEAT {
                peer.read_heartbeat(&path, event, now);
            } else if let Some(number) = marker_number(&name) {
                peer.saw_marker(number, event, now);
            } else {
                self.unexpected_files.push(name);
            }
        }
    }

    fn write_report(&self) -> Result<()> {
        let report = serde_json::json!({
            "session": self.session,
            "ran_for_seconds": (now_in_milliseconds() - self.started_at) / 1000,
            "written": self.written,
            "native_changes": self.native_changes.load(Ordering::Relaxed),
            "polled_changes": self.polled_changes.load(Ordering::Relaxed),
            "unexpected_files": self.unexpected_files,
            "peers": self.peers,
        });
        let text =
            serde_json::to_string_pretty(&report).internal_context("could not write the report")?;
        utils::write_atomically(&self.own().join("report.json"), text.as_bytes())
    }
}

impl Peer {
    fn read_segment(&mut self, path: &Path, now: u64, is_chunk: bool) {
        let records = match persistence::read_records(path) {
            Ok(records) => records,
            Err(error) => {
                self.read_failures.push(format!("{error:?}"));
                return;
            }
        };
        let stream = match is_chunk {
            true => &mut self.chunked,
            false => &mut self.appended,
        };
        match (records.torn_tail, stream.torn_since) {
            (true, None) => {
                stream.torn_tails += 1;
                stream.torn_since = Some(now);
            }
            (false, Some(since)) => {
                stream.longest_torn_in_milliseconds =
                    stream.longest_torn_in_milliseconds.max(now - since);
                stream.torn_since = None;
            }
            _ => {}
        }
        for record in &records.records {
            let Some(header) = record.split(|byte| *byte == b'\n').next() else {
                continue;
            };
            let Ok(stamp) = serde_json::from_slice::<Stamp>(header) else {
                self.read_failures
                    .push("a record that is no stamp".to_owned());
                continue;
            };
            if !stream.seen.insert(stamp.sequence) {
                continue;
            }
            if stream
                .seen
                .last()
                .is_some_and(|last| *last > stamp.sequence)
            {
                stream.records_out_of_order += 1;
            }
            stream
                .delays_in_milliseconds
                .push(now.saturating_sub(stamp.written_at_in_milliseconds));
            stream.records_seen += 1;
        }
    }

    fn read_heartbeat(&mut self, path: &Path, event: foldwatch::Event, now: u64) {
        if event == foldwatch::Event::Removed {
            self.heartbeats_missing += 1;
            return;
        }
        let stamp = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Stamp>(&bytes).ok());
        match stamp {
            Some(stamp) => {
                self.heartbeats_seen += 1;
                self.heartbeat_delays_in_milliseconds
                    .push(now.saturating_sub(stamp.written_at_in_milliseconds));
            }
            None => self.heartbeats_unreadable += 1,
        }
    }

    fn saw_marker(&mut self, number: u64, event: foldwatch::Event, now: u64) {
        match event {
            foldwatch::Event::Added | foldwatch::Event::Changed => {
                self.markers_created_seen += 1;
                if let Some(MarkerSeen::DeletedFirst(since)) = number
                    .checked_sub(1)
                    .and_then(|previous| self.markers_seen.get(&previous).copied())
                {
                    self.longest_gap_in_milliseconds =
                        self.longest_gap_in_milliseconds.max(now - since);
                    self.markers_seen.insert(number - 1, MarkerSeen::Deleted);
                }
                self.markers_seen.insert(number, MarkerSeen::Created);
            }
            foldwatch::Event::Removed => {
                let next_seen = self.markers_seen.contains_key(&(number + 1));
                let seen = if next_seen {
                    MarkerSeen::Deleted
                } else {
                    self.deletions_before_creations += 1;
                    MarkerSeen::DeletedFirst(now)
                };
                self.markers_seen.insert(number, seen);
            }
        }
    }
}

/// The session folder `path` is in, directly under `folder`.
fn session_of(folder: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(folder).ok()?;
    let mut components = relative.components();
    let session = components
        .next()?
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    components.next()?;
    Some(session)
}

fn payload_size(sequence: u64) -> usize {
    PAYLOAD_SIZES_IN_BYTES[(sequence % PAYLOAD_SIZES_IN_BYTES.len() as u64) as usize]
}

fn marker_number(name: &str) -> Option<u64> {
    name.strip_prefix("marker-")?
        .strip_suffix(&format!(".{MARKER_EXTENSION}"))?
        .parse()
        .ok()
}

fn now_in_milliseconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two probes in one folder see each other's records at once, in order,
    /// whole: what the measurement through a sync client is compared with.
    #[test]
    fn two_probes_in_one_folder_see_each_others_records() {
        let folder = tempfile::tempdir().unwrap();
        let mut probes = [
            Probe::start(folder.path().to_owned()).unwrap(),
            Probe::start(folder.path().to_owned()).unwrap(),
        ];
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(4) {
            for probe in &mut probes {
                probe.tick();
            }
            std::thread::sleep(TICK);
        }
        for probe in &probes {
            assert!(
                probe.written.failures.is_empty(),
                "{:?}",
                probe.written.failures
            );
            let [(_, peer)] = probe.peers.iter().collect::<Vec<_>>()[..] else {
                panic!("one peer expected, saw {}", probe.peers.len());
            };
            assert!(
                peer.appended.records_seen >= 2,
                "saw {} records",
                peer.appended.records_seen
            );
            assert_eq!(peer.appended.records_out_of_order, 0);
            assert!(peer.heartbeats_seen >= 1);
        }
    }
}
