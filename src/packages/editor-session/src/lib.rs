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
use utils::Result;

/// The folder Coollab keeps its files in, under each platform's profile
/// directories. Not `Coollab`, which is Coollab v1's.
pub const APP_FOLDER_NAME: &str = "Coollab2";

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

/// A written session record, deleted when dropped. A killed or crashed
/// editor never reaches `Drop`, which is why readers check the process id
/// and every new session sweeps out the files of dead ones.
pub struct SessionFile {
    path: PathBuf,
}

impl SessionFile {
    pub fn write(record: &SessionRecord) -> Result<Self> {
        let directory = sessions_directory()?;
        std::fs::create_dir_all(&directory).map_err(|error| {
            format!(
                "could not create the session directory {}: {error}",
                directory.display()
            )
        })?;
        sweep_dead_sessions(&directory);
        let path = directory.join(format!("{}.json", record.process_id));
        write_private(&path, &serde_json::to_string_pretty(record)?)?;
        Ok(Self { path })
    }
}

impl Drop for SessionFile {
    fn drop(&mut self) {
        // Best effort: readers skip a file whose process is gone anyway.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Every editor whose session file names a process that is still alive,
/// oldest first. Empty when no editor has ever run. A file that does not
/// parse is skipped - it is some other build's format, or half-written.
pub fn running_sessions() -> Result<Vec<SessionRecord>> {
    let directory = sessions_directory()?;
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "could not read the session directory {}: {error}",
                directory.display()
            )
            .into());
        }
    };
    let mut sessions: Vec<SessionRecord> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<SessionRecord>(&text).ok())
        .filter(|session| process_is_alive(session.process_id))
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
        .ok_or_else(|| {
            "no user profile directory for the session files (LOCALAPPDATA / HOME is not set)"
                .into()
        })
}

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
        if process_id != std::process::id() && !process_is_alive(process_id) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn process_is_alive(process_id: u32) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {process_id}"), "/NH"])
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout).contains(&process_id.to_string())
            })
    }
    #[cfg(not(windows))]
    {
        Path::new(&format!("/proc/{process_id}")).exists()
            || std::process::Command::new("kill")
                .args(["-0", &process_id.to_string()])
                .status()
                .is_ok_and(|status| status.success())
    }
}

/// Readable by this user only, where the platform lets us say so. On Windows
/// the profile directory is already the user's.
fn write_private(path: &Path, contents: &str) -> Result<()> {
    let describe = |error: std::io::Error| format!("could not write {}: {error}", path.display());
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
        std::fs::write(path, contents).map_err(|error| describe(error).into())
    }
}
