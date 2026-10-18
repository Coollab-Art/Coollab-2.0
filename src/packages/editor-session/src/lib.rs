//! The session directory: one file per running editor, saying how to reach it
//! and which build it is. The editor writes its own; clients - the
//! `coollab-mcp` shim, scripts - read them all to pick the instance they
//! mean, by launch time and commit rather than by whichever holds the
//! well-known port. Shared so the writer and the readers cannot drift apart.
//! See `178-Editor HTTP and MCP.md`.
//!
//! The directory is under the user's own profile, never a shared temp dir:
//! the token in each file is the server's security boundary, so nobody else
//! on the machine may read it.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, RunningLock, is_lock_held};

/// The folder Coollab keeps its files in, under each platform's profile
/// directories. Not `Coollab`, which is Coollab v1's.
pub const APP_FOLDER_NAME: &str = "Coollab2";

/// What an MCP client is told on connecting, beyond the tools themselves:
/// by the editor's server and by the `coollab-mcp` shim alike.
pub const MCP_INSTRUCTIONS: &str = "Drives a running Coollab editor. An error answered as a bug in Coollab, or as a feature it lacks, is worth reporting: prepare the report with `feedback.preview`, which sends nothing, show your user exactly what it holds, and send it with `feedback.send` only once they agree. You can write a better report than most users - the steps you took, the commands you ran - so say them in its message.";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionRecord {
    pub port: u16,
    /// What a client must present to the server to be believed.
    pub token: String,
    pub process_id: u32,
    pub project: String,
    pub launched_at_unix_seconds: u64,
    pub build: BuildIdentity,
}

/// What tells one build of the editor from another.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildIdentity {
    pub executable: String,
    pub git_commit: String,
    /// The executable's modification time. `None` when it could not be read.
    pub built_at_unix_seconds: Option<u64>,
    pub version: String,
}

/// A written session record, deleted when dropped, beside a lock file held
/// for as long as the editor runs. A killed or crashed editor never reaches
/// `Drop`, but the OS releases its lock: readers skip a record whose lock
/// nobody holds, and every new session sweeps out those files.
pub struct SessionFile {
    path: PathBuf,
    lock: Option<RunningLock>,
}

impl SessionFile {
    pub fn write(record: &SessionRecord) -> Result<Self> {
        Self::write_in(&sessions_directory()?, record)
    }

    fn write_in(directory: &Path, record: &SessionRecord) -> Result<Self> {
        std::fs::create_dir_all(directory).with_context(|| {
            format!(
                "could not create the session directory {}",
                directory.display()
            )
        })?;
        sweep_dead_sessions(directory);
        // Locked before the record exists, so no reader ever finds a record
        // whose lock is not held yet.
        let lock = RunningLock::acquire(&lock_path(directory, record.process_id))?;
        let path = directory.join(format!("{}.json", record.process_id));
        let json = serde_json::to_string_pretty(record)
            .internal_context("the session record does not serialize")?;
        write_private(&path, &json)?;
        Ok(Self {
            path,
            lock: Some(lock),
        })
    }
}

impl Drop for SessionFile {
    fn drop(&mut self) {
        // Best effort: readers skip a record whose lock nobody holds anyway.
        let _ = std::fs::remove_file(&self.path);
        if let Some(lock) = self.lock.take() {
            lock.release();
        }
    }
}

/// The file a running editor keeps locked, beside its record.
fn lock_path(directory: &Path, process_id: u32) -> PathBuf {
    directory.join(format!("{process_id}.lock"))
}

/// Every editor still running, oldest first. Empty when no editor has ever run. A file that does not
/// parse is skipped - it is some other build's format, or half-written.
pub fn running_sessions() -> Result<Vec<SessionRecord>> {
    running_sessions_in(&sessions_directory()?)
}

fn running_sessions_in(directory: &Path) -> Result<Vec<SessionRecord>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(Error::from(error).context(format!(
                "could not read the session directory {}",
                directory.display()
            )));
        }
    };
    let mut sessions: Vec<SessionRecord> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<SessionRecord>(&text).ok())
        .filter(|session| is_lock_held(&lock_path(directory, session.process_id)))
        .collect();
    sessions.sort_by_key(|session| session.launched_at_unix_seconds);
    Ok(sessions)
}

pub fn sessions_directory() -> Result<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })
    };
    base.map(|base| base.join(APP_FOLDER_NAME).join("sessions"))
        .context("no user profile directory for the session files (LOCALAPPDATA / HOME is not set)")
}

/// Deletes the record and the lock file of every editor that is gone.
fn sweep_dead_sessions(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(process_id) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.parse::<u32>().ok())
        else {
            continue;
        };
        if process_id != std::process::id() && !is_lock_held(&lock_path(directory, process_id)) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Readable by this user only, where the platform lets us say so. On Windows
/// the profile directory is already the user's.
fn write_private(path: &Path, contents: &str) -> Result<()> {
    let describe = |error: std::io::Error| {
        Error::from(error).context(format!("could not write {}", path.display()))
    };
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(describe)?;
        file.write_all(contents.as_bytes()).map_err(describe)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents).map_err(describe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(process_id: u32) -> SessionRecord {
        SessionRecord {
            port: 1509,
            token: "token".to_owned(),
            process_id,
            project: "untitled".to_owned(),
            launched_at_unix_seconds: u64::from(process_id),
            build: BuildIdentity {
                executable: "coollab".to_owned(),
                git_commit: "abc".to_owned(),
                built_at_unix_seconds: None,
                version: "2.0.0".to_owned(),
            },
        }
    }

    /// An editor that died without cleaning up is not listed, and the next
    /// one to start deletes its files.
    #[test]
    fn a_dead_editor_is_not_listed_and_is_swept() {
        let directory = tempfile::tempdir().unwrap();
        let mut dead = SessionFile::write_in(directory.path(), &record(1)).unwrap();
        // As a crash: the OS releases the lock, nothing deletes the record.
        drop(dead.lock.take());
        dead.path = PathBuf::new();
        let _alive = SessionFile::write_in(directory.path(), &record(2)).unwrap();

        let running = running_sessions_in(directory.path()).unwrap();
        assert_eq!(
            running
                .iter()
                .map(|session| session.process_id)
                .collect::<Vec<_>>(),
            [2]
        );
        assert!(!directory.path().join("1.json").exists());
    }
}
