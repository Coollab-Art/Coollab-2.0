//! The other sessions writing the open project: their segments, watched as
//! the library's files are (`watching`), merged into the document as they
//! arrive - a teammate's through a sync client, another window's at once -
//! and their heartbeats, which say who is still there. A heartbeat is a new
//! file every [`HEARTBEAT_EVERY`], never one file rewritten: a sync client
//! holds back a file that keeps changing (measured on Drive, `207-Project
//! Document and Sync.md`).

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
struct Heartbeat {
    written_at_unix_seconds: u64,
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
                let sync = folder::sync_folder(&folder);
                move || {
                    std::fs::create_dir_all(&sync)
                        .with_context(|| format!("could not create '{}'", sync.display()))?;
                    foldwatch::Watcher::new([&sync], ["segment", "json5"])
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
    pub records: Vec<Vec<u8>>,
    /// The time of each session's newest heartbeat read, by session.
    pub heartbeats: Vec<(String, u64)>,
    pub failure: Option<Error>,
}

/// What the sessions other than `session` wrote that changed: their
/// segments' records and their heartbeats. A record torn at a segment's end
/// is one its session is still writing: read on its next change.
fn read_others(watcher: &foldwatch::Watcher, session: &str) -> ReadFromOthers {
    let (events, watch_errors) = watcher.take_events();
    let mut read = ReadFromOthers {
        records: Vec::new(),
        heartbeats: Vec::new(),
        failure: None,
    };
    let mut errors = watch_errors;
    for (path, event) in events {
        let Some(writer) = folder::session_of_file(&path) else {
            continue;
        };
        if event == foldwatch::Event::Removed || writer == session {
            continue;
        }
        if is_heartbeat(&path) {
            // Gone already, or mid-write: the next one says it.
            if let Some(heartbeat) = std::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Heartbeat>(&bytes).ok())
            {
                read.heartbeats
                    .push((writer, heartbeat.written_at_unix_seconds));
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

fn is_heartbeat(path: &Path) -> bool {
    utils::display_filename(path).starts_with(HEARTBEAT_PREFIX)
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
            let is_current = {
                let (folder, session) = (self.folder.clone(), self.session.clone());
                task.main(move |editor: &mut EditorState| {
                    editor.is_current_session(&folder, &session)
                })
                .await?
            };
            if !is_current {
                return Ok(());
            }
            let own = own.clone();
            let written = task.blocking(move || write_heartbeat(&own, number)).await?;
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

/// Writes heartbeat `number` into the session's folder `own`, then removes
/// the older ones.
fn write_heartbeat(own: &Path, number: u64) -> Result<()> {
    let heartbeat = Heartbeat {
        written_at_unix_seconds: now_unix_seconds(),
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
