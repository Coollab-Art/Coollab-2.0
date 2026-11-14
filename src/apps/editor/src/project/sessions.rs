//! The other sessions writing the open project: their segments, watched as
//! the library's files are (`watching`), merged into the document as they
//! arrive - a teammate's through a sync client, another window's at once -
//! and their heartbeats, which say who is still there and which version of
//! the document they hold - what lets a consolidation delete the files a
//! snapshot covers (`folder`). A heartbeat is a new file every
//! [`HEARTBEAT_EVERY`], never one file rewritten: a sync client holds back a
//! file that keeps changing (measured on Google Drive,
//! `207-Project Document and Sync.md`). A snapshot another session wrote is merged in when it arrives.

use super::folder::{self, ProjectFile};
use crate::editor_state::EditorState;
use loro::VersionVector;
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result, ResultExt, foldwatch};

/// How often a session says it is still there.
const HEARTBEAT_EVERY: Duration = Duration::from_secs(30);
/// How long after its last heartbeat a session counts as gone: Google Drive took up
/// to 90 seconds to carry one, which leaves room for one missed.
pub const GONE_AFTER: Duration = Duration::from_secs(180);

/// Read by other builds: a change to the heartbeat gets a migration.
const HEARTBEAT_MIGRATIONS: &[Migration] = &[];

/// What a heartbeat file holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heartbeat {
    pub written_at_unix_seconds: u64,
    /// The version of the document its session holds
    /// (`VersionVector::encode`): its acknowledgement that the files a
    /// snapshot of an older version covers may go.
    pub version: Vec<u8>,
}

impl Heartbeat {
    /// That a session holding `version` is here now.
    pub fn new(version: &VersionVector) -> Self {
        Self {
            written_at_unix_seconds: utils::now_unix_seconds(),
            version: version.encode(),
        }
    }

    /// How long before `now_unix_seconds` it was written: written by another
    /// machine, so by another clock, trusted to be set within a minute.
    pub fn age(&self, now_unix_seconds: u64) -> Duration {
        Duration::from_secs(now_unix_seconds.saturating_sub(self.written_at_unix_seconds))
    }

    /// Whether its session counts as still there at `now_unix_seconds`.
    pub fn is_fresh(&self, now_unix_seconds: u64) -> bool {
        self.age(now_unix_seconds) < GONE_AFTER
    }

    /// Whether its session holds everything of `version`.
    pub fn holds(&self, version: &VersionVector) -> bool {
        VersionVector::decode(&self.version).is_ok_and(|held| held.includes_vv(version))
    }
}

/// The heartbeat at `path`; `None` when it is gone already, mid-write, or
/// written by a newer build - the next one says it, or the session is taken
/// for gone.
pub fn read_heartbeat(path: &Path) -> Option<Heartbeat> {
    let bytes = utils::read_file(path).ok()??;
    let text = std::str::from_utf8(&bytes).ok()?;
    persistence::decode_versioned(text, HEARTBEAT_MIGRATIONS, "a heartbeat").ok()
}

/// Whether a session said goodbye: held while one of its heartbeats is
/// written or removed, so none is written after the goodbye.
#[derive(Clone, Debug, Default)]
pub struct Presence(Arc<Mutex<bool>>);

impl Presence {
    /// Runs `write` unless the session said goodbye.
    fn unless_gone(&self, write: impl FnOnce() -> Result<()>) -> Result<()> {
        let said_goodbye = utils::lock(&self.0);
        if *said_goodbye {
            return Ok(());
        }
        write()
    }

    /// Marks the session gone and runs `remove`, once a write in flight
    /// landed.
    fn leave(&self, remove: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut said_goodbye = utils::lock(&self.0);
        *said_goodbye = true;
        remove()
    }
}

/// Builds the watcher of the project's other sessions - on the Blocking
/// lane, since it lists their files - and hands it to the editor.
#[derive(Debug)]
pub struct StartWatchingSessions {
    pub folder: PathBuf,
    /// This session's name: its own files are not watched.
    pub session: String,
}

impl Task for StartWatchingSessions {
    type Output = ();

    fn name(&self) -> String {
        "Start watching the project's other sessions".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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
                let (coollab, own) = (
                    folder::coollab_folder(&folder),
                    folder::session_folder(&folder, &session),
                );
                move || {
                    std::fs::create_dir_all(&own)
                        .with_context(|| format!("could not create '{}'", own.display()))?;
                    foldwatch::Watcher::new_excluding([&coollab], ProjectFile::EXTENSIONS, [own])
                        .context("could not watch the project's other sessions")
                }
            })
            .await?;
        task.main(move |editor: &mut EditorState| match watched {
            Ok(watcher) => editor.watch_sessions(&folder, &session, watcher),
            Err(error) => editor.errors.report(
                error.fix("changes made elsewhere will show once the project is opened again"),
                None,
            ),
        })
        .await
    }
}

/// Reads what the other sessions wrote that the watcher reported changed,
/// and hands it to the editor to merge: spawned once their changes have
/// settled (`watching`).
pub struct ReadSessions {
    pub watcher: Weak<foldwatch::Watcher>,
    pub folder: PathBuf,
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

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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
        // Replaced by a watcher of another session: nothing left to read.
        let Some(watcher) = self.watcher.upgrade() else {
            return Ok(());
        };
        let folder = self.folder;
        let read = task
            .blocking(move || read_others(&watcher, &folder))
            .await?;
        task.main(move |editor: &mut EditorState| editor.merge_sessions(read))
            .await
    }
}

/// What other sessions wrote since the last read.
#[derive(Default)]
pub struct ReadFromOthers {
    /// Their segments' records, and the snapshots that arrived.
    pub records: Vec<Vec<u8>>,
    /// Each heartbeat read, by session.
    pub heartbeats: Vec<(String, Heartbeat)>,
    pub failure: Option<Error>,
}

/// What the other sessions of the project in `folder` wrote that changed:
/// their segments' records, the snapshots, their heartbeats. A record torn at
/// a segment's end is one its session is still writing: read on its next
/// change. The records read before are read again, which merging ignores.
fn read_others(watcher: &foldwatch::Watcher, folder: &Path) -> ReadFromOthers {
    let (events, mut errors) = watcher.take_events();
    let mut read = ReadFromOthers::default();
    for (path, event) in events {
        if event == foldwatch::Event::Removed {
            continue;
        }
        match ProjectFile::parse(folder, &path) {
            Some(ProjectFile::Snapshot { .. }) => match utils::read_file(&path) {
                Ok(Some(bytes)) => read.records.push(bytes),
                // Gone again: deleted by a later consolidation.
                Ok(None) => {}
                Err(error) => errors.push(error),
            },
            Some(ProjectFile::Heartbeat { session, .. }) => {
                if let Some(heartbeat) = read_heartbeat(&path) {
                    read.heartbeats.push((session, heartbeat));
                }
            }
            Some(ProjectFile::Segment { .. }) => match persistence::read_records(&path) {
                Ok(segment) => read.records.extend(segment.records),
                Err(error) => errors.push(error),
            },
            None => {}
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

/// Says this session is still there: a new heartbeat file every
/// [`HEARTBEAT_EVERY`], holding the version of the document it holds, the
/// older ones removed - a reader takes the newest it finds, since a removal
/// can reach it before the file that replaced it. Cancelled as the session
/// ends (`project::Session::end`).
#[derive(Debug)]
pub struct WriteHeartbeats {
    pub folder: PathBuf,
    pub session: String,
    pub presence: Presence,
}

impl Task for WriteHeartbeats {
    type Output = ();

    fn name(&self) -> String {
        "Tell the project's other sessions this one is here".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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

    /// The session holds it, and ends it.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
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
        for number in 0u64.. {
            let version = task
                .main(|editor: &mut EditorState| editor.document_version())
                .await?;
            let heartbeat = Heartbeat::new(&version);
            let written = {
                let (folder, session, presence) = (
                    self.folder.clone(),
                    self.session.clone(),
                    self.presence.clone(),
                );
                task.blocking(move || {
                    presence.unless_gone(|| write_heartbeat(&folder, &session, number, &heartbeat))
                })
                .await?
            };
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

/// Writes the heartbeat `number` of the session `session` of the project in
/// `folder`, then removes every other one of that session.
pub(crate) fn write_heartbeat(
    folder: &Path,
    session: &str,
    number: u64,
    heartbeat: &Heartbeat,
) -> Result<()> {
    let path = ProjectFile::Heartbeat {
        session: session.to_owned(),
        number,
    }
    .path(folder);
    utils::write_atomically(
        &path,
        &persistence::encode_versioned(HEARTBEAT_MIGRATIONS, heartbeat)?,
    )?;
    remove_heartbeats(folder, session, Some(&path))
}

/// Removes the heartbeats of the session `session`, but `keep`.
fn remove_heartbeats(folder: &Path, session: &str, keep: Option<&Path>) -> Result<()> {
    for file in utils::dir_entries(&folder::session_folder(folder, session))? {
        let is_heartbeat = matches!(
            ProjectFile::parse(folder, &file),
            Some(ProjectFile::Heartbeat { .. })
        );
        if is_heartbeat && Some(file.as_path()) != keep {
            utils::remove_if_exists(&file)?;
        }
    }
    Ok(())
}

/// Removes this session's heartbeats as it ends - the project closed or
/// saved elsewhere, the editor quit - so the others take it for gone at once
/// rather than after [`GONE_AFTER`], and need not wait for it to acknowledge
/// anything. A session that crashed leaves them, and is gone after
/// `GONE_AFTER`.
#[derive(Debug)]
pub struct SayGoodbye {
    pub folder: PathBuf,
    pub session: String,
    pub presence: Presence,
}

impl Task for SayGoodbye {
    type Output = ();

    fn name(&self) -> String {
        "Tell the project's other sessions this one left".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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
        let Self {
            folder,
            session,
            presence,
        } = self;
        task.blocking(move || presence.leave(|| remove_heartbeats(&folder, &session, None)))
            .await?
    }
}

/// Wakes the session once the first of the others still here would go
/// stale: who is here changes, and a consolidation waiting on it may finish.
#[derive(Debug)]
pub struct NoticeGoneSessions {
    pub folder: PathBuf,
    pub session: String,
    pub after: Duration,
}

impl Task for NoticeGoneSessions {
    type Output = ();

    fn name(&self) -> String {
        "Notice the project's sessions that left".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only sleeps, then applies.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// The session holds it, and replaces it with the next one.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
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
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        task.sleep(self.after).await;
        let Self {
            folder, session, ..
        } = self;
        task.main(move |editor: &mut EditorState| editor.sessions_changed(&folder, &session))
            .await
    }
}

/// Deletes the files a consolidation's snapshot covers, once every live
/// session holds its version (`folder::Consolidation`). One already gone is
/// no failure: another session's consolidation covered it too.
#[derive(Debug)]
pub struct DeleteCovered {
    pub files: Vec<PathBuf>,
}

impl Task for DeleteCovered {
    type Output = ();

    fn name(&self) -> String {
        "Tidy up the project's history".to_owned()
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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
                    .filter_map(|file| utils::remove_if_exists(file).err())
                    .collect::<Vec<_>>()
            })
            .await?;
        match Error::merged("some files could not be removed", errors) {
            Some(error) => Err(folder::could_not_tidy_up(error)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session's heartbeats never pile up: each new one replaces the older
    /// ones, a crashed run's leftovers included, and reads back.
    #[test]
    fn a_new_heartbeat_replaces_the_older_ones() {
        let folder = tempfile::tempdir().unwrap();
        let heartbeat = Heartbeat::new(&VersionVector::new());
        for number in [7, 0, 1, 2] {
            write_heartbeat(folder.path(), "session", number, &heartbeat).unwrap();
        }
        let heartbeats =
            utils::dir_entries(&folder::session_folder(folder.path(), "session")).unwrap();
        assert_eq!(heartbeats.len(), 1);
        let read = read_heartbeat(&heartbeats[0]).unwrap();
        assert!(read.is_fresh(utils::now_unix_seconds()));
        assert!(read.holds(&VersionVector::new()));
    }

    /// Once the session said goodbye, a heartbeat whose write was already
    /// on its way writes nothing: the others never see it come back.
    #[test]
    fn no_heartbeat_is_written_after_the_goodbye() {
        let folder = tempfile::tempdir().unwrap();
        let presence = Presence::default();
        let heartbeat = Heartbeat::new(&VersionVector::new());
        presence
            .unless_gone(|| write_heartbeat(folder.path(), "session", 0, &heartbeat))
            .unwrap();
        presence
            .leave(|| remove_heartbeats(folder.path(), "session", None))
            .unwrap();
        presence
            .unless_gone(|| write_heartbeat(folder.path(), "session", 1, &heartbeat))
            .unwrap();
        let session = folder::session_folder(folder.path(), "session");
        assert!(utils::dir_entries(&session).unwrap().is_empty());
    }
}
