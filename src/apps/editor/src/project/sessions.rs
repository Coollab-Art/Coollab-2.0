//! The other sessions writing the open project: their segments, watched as
//! the library's files are (`watching`), merged into the document as they
//! arrive - a teammate's through a sync client, another window's at once -
//! and their heartbeats, which say who is still there and which snapshots
//! they hold - what lets a consolidation delete the files a snapshot covers
//! (`folder`). A heartbeat is a new file every [`HEARTBEAT_EVERY`], never
//! one file rewritten: a sync client holds back a file that keeps changing
//! (measured on Drive, `207-Project Document and Sync.md`). A snapshot
//! another session wrote is merged in when it arrives.

use super::folder;
use crate::editor_state::EditorState;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result, ResultExt, foldwatch};

/// How often a session says it is still there.
const HEARTBEAT_EVERY: Duration = Duration::from_secs(30);
/// How long after its last heartbeat a session counts as gone: Drive took up
/// to 90 seconds to carry one, which leaves room for one missed.
pub const GONE_AFTER: Duration = Duration::from_secs(180);

const HEARTBEAT_PREFIX: &str = "heartbeat-";

/// What a heartbeat file holds.
#[derive(Serialize, Deserialize)]
pub struct Heartbeat {
    pub written_at_unix_seconds: u64,
    /// The snapshots its session holds, by file name: its acknowledgement
    /// that the files they cover may go.
    #[serde(default)]
    pub snapshots: Vec<String>,
}

impl Heartbeat {
    /// Whether its session counts as still there.
    pub fn is_fresh(&self) -> bool {
        now_unix_seconds().saturating_sub(self.written_at_unix_seconds) < GONE_AFTER.as_secs()
    }
}

/// The newest heartbeat in the session folder `session`, if one reads.
pub fn newest_heartbeat(session: &Path) -> Option<Heartbeat> {
    utils::dir_entries(session)
        .ok()?
        .iter()
        .filter(|file| is_heartbeat(file))
        .filter_map(read_heartbeat)
        .max_by_key(|heartbeat| heartbeat.written_at_unix_seconds)
}

/// The heartbeat at `path`; `None` when it is gone already, or mid-write.
fn read_heartbeat(path: &PathBuf) -> Option<Heartbeat> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The wall clock, in seconds: what heartbeats from other machines are
/// compared with - their clocks are trusted to be set within a minute.
pub fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Builds the watcher of the segments of the project in `folder` - on the
/// Blocking lane, since it lists them - and hands it to the editor.
#[derive(Debug)]
pub struct StartWatchingSessions {
    pub folder: PathBuf,
    /// This session's name: its own segments are not merged back.
    pub session: String,
}

impl Task for StartWatchingSessions {
    type Output = ();

    fn name(&self) -> String {
        "Start watching the project's other sessions".to_owned()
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
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It brings in the changes made in the project's other sessions: cancelled, they would not show until the project is opened again".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let Self { folder, session } = self;
        let watched = task
            .blocking({
                let (sync, coollab) = (
                    folder::sync_folder(&folder),
                    folder::coollab_folder(&folder),
                );
                move || {
                    std::fs::create_dir_all(&sync)
                        .with_context(|| format!("could not create '{}'", sync.display()))?;
                    foldwatch::Watcher::new([&coollab], ["segment", "json5", "loro"])
                        .context("could not watch the project's other sessions")
                }
            })
            .await?;
        task.main(move |editor: &mut EditorState| match watched {
            Ok(watcher) => editor.watch_sessions(folder, session, watcher),
            Err(error) => editor.errors.report(
                error.fix("changes made elsewhere will show once the project is opened again"),
                None,
            ),
        })
        .await
    }
}

/// Reads the segments of other sessions the watcher reported changed, and
/// hands their records to the editor to merge: spawned once their changes
/// have settled (`watching`).
pub struct ReadSessions {
    pub watcher: Weak<foldwatch::Watcher>,
    pub session: String,
}

impl std::fmt::Debug for ReadSessions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ReadSessions")
    }
}

impl Task for ReadSessions {
    type Output = ();

    fn name(&self) -> String {
        "Bring in the project's changes made elsewhere".to_owned()
    }

    /// What it brings in likely changes what is on screen.
    fn family(&self) -> Family {
        Family::Visible
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    /// The trigger's `max_delay` is the deadline.
    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It brings in changes made in the project's other sessions: cancelled, those would not show until the next ones".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        // Replaced by a watcher of another project: nothing left to read.
        let Some(watcher) = self.watcher.upgrade() else {
            return Ok(());
        };
        let session = self.session;
        let read = task
            .blocking(move || read_others(&watcher, &session))
            .await?;
        task.main(move |editor: &mut EditorState| editor.merge_sessions(read))
            .await
    }
}

/// What other sessions wrote since the last read.
pub struct ReadFromOthers {
    /// Their segments' records, and the snapshots that arrived.
    pub records: Vec<Vec<u8>>,
    /// The snapshots that arrived, by file name.
    pub snapshots: Vec<String>,
    /// Each heartbeat read, by session.
    pub heartbeats: Vec<(String, Heartbeat)>,
    pub failure: Option<Error>,
}

/// What the sessions other than `session` wrote that changed: their
/// segments' records and their heartbeats. A record torn at a segment's end
/// is one its session is still writing: read on its next change.
fn read_others(watcher: &foldwatch::Watcher, session: &str) -> ReadFromOthers {
    let (events, watch_errors) = watcher.take_events();
    let mut read = ReadFromOthers {
        records: Vec::new(),
        snapshots: Vec::new(),
        heartbeats: Vec::new(),
        failure: None,
    };
    let mut errors = watch_errors;
    for (path, event) in events {
        if event == foldwatch::Event::Removed {
            continue;
        }
        if folder::is_snapshot(&path) {
            match utils::read_file(&path) {
                Ok(Some(bytes)) => {
                    read.records.push(bytes);
                    read.snapshots.push(utils::display_filename(&path));
                }
                // Gone again: deleted by a later consolidation.
                Ok(None) => {}
                Err(error) => errors.push(error),
            }
            continue;
        }
        let Some(writer) = folder::session_of_file(&path) else {
            continue;
        };
        if writer == session {
            continue;
        }
        if is_heartbeat(&path) {
            // Gone already, or mid-write: the next one says it.
            if let Some(heartbeat) = read_heartbeat(&path) {
                read.heartbeats.push((writer, heartbeat));
            }
            continue;
        }
        if !folder::is_segment(&path) {
            continue;
        }
        match persistence::read_records(&path) {
            Ok(segment) => read.records.extend(segment.records),
            Err(error) => errors.push(error),
        }
    }
    read.failure =
        Error::merged("some changes made elsewhere could not be read", errors).map(|error| {
            error.fix(
                "they are read again on their next change, or when the project is opened again",
            )
        });
    read
}

pub fn is_heartbeat(path: &Path) -> bool {
    utils::display_filename(path).starts_with(HEARTBEAT_PREFIX)
}

/// Removes this session's heartbeats as it ends - the project closed, the
/// editor quit - so the others take it for gone at once rather than after
/// [`GONE_AFTER`], and need not wait for it to acknowledge anything. A
/// session that crashed leaves them, and is gone after `GONE_AFTER`.
#[derive(Debug)]
pub struct SayGoodbye {
    pub folder: PathBuf,
    pub session: String,
}

impl Task for SayGoodbye {
    type Output = ();

    fn name(&self) -> String {
        "Tell the project's other sessions this one left".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    /// Quick, and what spares the others a wait of minutes.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let own = folder::sync_folder(&self.folder).join(&self.session);
        task.blocking(move || {
            for heartbeat in utils::dir_entries(&own)?
                .iter()
                .filter(|file| is_heartbeat(file))
            {
                utils::remove_path(heartbeat)?;
            }
            Ok(())
        })
        .await?
    }
}

/// Deletes the files a consolidation's snapshot covers, once every live
/// session holds it (`folder::Consolidation`). One already gone is no
/// failure: another session's consolidation covered it too.
#[derive(Debug)]
pub struct DeleteCovered {
    pub files: Vec<PathBuf>,
}

impl Task for DeleteCovered {
    type Output = ();

    fn name(&self) -> String {
        "Tidy up the project's history".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    /// What is left is deleted by the next consolidation.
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
        let files = self.files;
        let errors = task
            .blocking(move || {
                files
                    .iter()
                    .filter(|file| file.exists())
                    .filter_map(|file| utils::remove_path(file).err())
                    .collect::<Vec<_>>()
            })
            .await?;
        match Error::merged("could not tidy up the project's history", errors) {
            Some(error) => Err(error.fix("check the project's folder is writable")),
            None => Ok(()),
        }
    }
}

/// Says this session is still there: a new heartbeat file every
/// [`HEARTBEAT_EVERY`], the older ones removed - a reader takes the newest it
/// finds, since a removal can reach it before the file that replaced it. Ends
/// once the editor has another project or session open.
#[derive(Debug)]
pub struct WriteHeartbeats {
    pub folder: PathBuf,
    pub session: String,
}

impl Task for WriteHeartbeats {
    type Output = ();

    fn name(&self) -> String {
        "Tell the project's other sessions this one is here".to_owned()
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
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It tells the project's other sessions this one is still here: cancelled, they would take it for gone".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let own = folder::sync_folder(&self.folder).join(&self.session);
        for number in 0u64.. {
            let snapshots = {
                let (folder, session) = (self.folder.clone(), self.session.clone());
                task.main(move |editor: &mut EditorState| editor.held_snapshots(&folder, &session))
                    .await?
            };
            let Some(snapshots) = snapshots else {
                return Ok(());
            };
            let own = own.clone();
            let written = task
                .blocking(move || write_heartbeat(&own, number, snapshots))
                .await?;
            if let Err(error) = written {
                task.main(move |editor: &mut EditorState| {
                    editor.errors.report(
                        error
                            .context("could not tell the project's other sessions this one is here")
                            .fix("check the project's folder is writable"),
                        None,
                    )
                })
                .await?;
            }
            task.sleep(HEARTBEAT_EVERY).await;
        }
        Ok(())
    }
}

/// Writes heartbeat `number`, holding `snapshots`, into the session's folder
/// `own`, then removes the older ones.
fn write_heartbeat(own: &Path, number: u64, snapshots: Vec<String>) -> Result<()> {
    let heartbeat = Heartbeat {
        written_at_unix_seconds: now_unix_seconds(),
        snapshots,
    };
    let bytes = serde_json::to_vec(&heartbeat).internal_context("could not encode a heartbeat")?;
    utils::write_atomically(
        &own.join(format!("{HEARTBEAT_PREFIX}{number}.json5")),
        &bytes,
    )?;
    for older in utils::dir_entries(own)? {
        let older_number = utils::display_filename(&older)
            .strip_prefix(HEARTBEAT_PREFIX)
            .and_then(|rest| rest.strip_suffix(".json5"))
            .and_then(|digits| digits.parse::<u64>().ok());
        if older_number.is_some_and(|older_number| older_number < number) {
            utils::remove_path(&older)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session's heartbeats never pile up: each new one replaces the older
    /// ones, and the newest is what a reader takes.
    #[test]
    fn a_new_heartbeat_replaces_the_older_ones() {
        let own = tempfile::tempdir().unwrap();
        for number in 0..3 {
            write_heartbeat(own.path(), number, vec![format!("snapshot-{number}")]).unwrap();
        }
        let heartbeats: Vec<PathBuf> = utils::dir_entries(own.path())
            .unwrap()
            .into_iter()
            .filter(|file| is_heartbeat(file))
            .collect();
        assert_eq!(heartbeats.len(), 1);
        let newest = newest_heartbeat(own.path()).unwrap();
        assert_eq!(newest.snapshots, ["snapshot-2"]);
        assert!(newest.is_fresh());
    }
}
