//! The session directory: one file per running editor, saying how to reach it
//! and which build it is. How a client finds the instance it means - the one
//! it just launched, by launch time and commit, rather than whichever holds
//! the well-known port - and where the token lives. The directory is under
//! the user's own profile, never a shared temp dir: the token is the
//! security boundary, so nobody else on the machine may read it. See
//! `178-Editor HTTP and MCP.md`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use utils::Result;

#[derive(Serialize, Deserialize)]
pub struct SessionRecord {
    pub port: u16,
    pub token: String,
    pub process_id: u32,
    pub project: String,
    pub launched_at_unix_seconds: u64,
    /// `commands::build_identity()`: executable, commit, build time.
    pub build: serde_json::Value,
}

/// A written session record, deleted when dropped.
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
        let json = serde_json::to_string_pretty(record)?;
        write_private(&path, &json)?;
        Ok(Self { path })
    }
}

/// Removes the files of editors that are no longer running. A killed or
/// crashed editor never reaches `Drop`, so its file would otherwise stay
/// until someone deleted it by hand; every start of a new editor tidies up.
fn sweep_dead_sessions(directory: &std::path::Path) {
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

/// Kept in step with the same check in `editor-mcp`.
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
        std::path::Path::new(&format!("/proc/{process_id}")).exists()
            || std::process::Command::new("kill")
                .args(["-0", &process_id.to_string()])
                .status()
                .is_ok_and(|status| status.success())
    }
}

impl Drop for SessionFile {
    fn drop(&mut self) {
        // Best effort: a crashed editor leaves its file too, and a client
        // checks the process id before trusting one.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Where the session files live. Shared with the `editor-mcp` shim, which
/// reads them - keep the two in step.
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
    base.map(|base| base.join("Coollab").join("sessions"))
        .ok_or_else(|| {
            "no user profile directory to put the session file in (LOCALAPPDATA / HOME is not set)"
                .into()
        })
}

/// 32 random bytes, hex. What a client must present to be believed.
pub fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("could not draw a session token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Writes the file readable by this user only, where the platform lets us
/// say so. On Windows the profile directory is already the user's.
fn write_private(path: &std::path::Path, contents: &str) -> Result<()> {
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
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents)
            .map_err(|error| format!("could not write {}: {error}", path.display()).into())
    }
}
