//! `coollab-mcp`: the stdio MCP server an MCP client spawns, which forwards
//! every message to a running Coollab editor's `POST /mcp`. It knows nothing
//! about the commands - it proxies JSON-RPC as opaque messages - so adding a
//! command needs no change here. What it adds is the choice of *which*
//! editor, from the session directory the editor writes, and a clear answer
//! when there is none instead of a connection refused.
//!
//! Selection is explicit, never a guess: one running editor is used, several
//! are listed and refused until one is named with the `instances.select`
//! tool, none gives a message saying to start Coollab. A stale debug build
//! left running is exactly what a guess would silently pick.
//!
//! Stdio transport: one JSON-RPC message per line on stdin, one per line on
//! stdout. Logging goes to stderr, which the client shows and never parses.
//! Why a shim and not a URL: `178-Editor HTTP and MCP.md`.

use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

/// One running editor, as its session file describes it. Kept in step with
/// `editor/src/command/server/session.rs`.
#[derive(Clone, Deserialize)]
struct Session {
    port: u16,
    token: String,
    process_id: u32,
    project: String,
    launched_at_unix_seconds: u64,
    build: Value,
}

fn main() {
    let mut selected: Option<Session> = None;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(error) => {
                eprintln!("coollab-mcp: not JSON, ignored: {error}");
                continue;
            }
        };
        if let Some(answer) = answer(&message, &mut selected)
            && let Ok(text) = serde_json::to_string(&answer)
        {
            let _ = writeln!(stdout, "{text}");
            let _ = stdout.flush();
        }
    }
}

/// Answers one message: locally for the instance tools and when no editor
/// can be reached, by forwarding otherwise. `None` for a notification.
fn answer(message: &Value, selected: &mut Option<Session>) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let tool = (method == "tools/call")
        .then(|| params.get("name").and_then(Value::as_str))
        .flatten();

    // The two tools that are the shim's own.
    match tool {
        Some("instances.list") => {
            return Some(result(id, tool_text(&describe_instances(&running_sessions()))));
        }
        Some("instances.select") => {
            let port = params["arguments"]["port"].as_u64();
            let sessions = running_sessions();
            return Some(match sessions.iter().find(|session| Some(u64::from(session.port)) == port) {
                Some(session) => {
                    *selected = Some(session.clone());
                    result(id, tool_text(&format!("Selected the editor on port {}.", session.port)))
                }
                None => result(
                    id,
                    tool_error(&format!(
                        "No running editor on that port.\n{}",
                        describe_instances(&sessions)
                    )),
                ),
            });
        }
        _ => {}
    }

    let session = match choose(selected) {
        Ok(session) => session,
        // The client sees a clear sentence in the tool result rather than a
        // dead connection; `initialize` has to succeed for that to be seen at all.
        Err(reason) if method == "initialize" => {
            eprintln!("coollab-mcp: {reason}");
            return Some(result(id, initialize_result()));
        }
        Err(_) if method == "tools/list" => {
            return Some(result(id, json!({ "tools": own_tools() })));
        }
        Err(reason) => return Some(result(id, tool_error(&reason))),
    };

    match forward(&session, message) {
        Ok(mut answer) => {
            // The client must also see the shim's own tools.
            if method == "tools/list"
                && let Some(tools) = answer["result"]["tools"].as_array_mut()
            {
                tools.extend(own_tools());
            }
            Some(answer)
        }
        Err(error) => {
            *selected = None;
            Some(result(
                id,
                tool_error(&format!(
                    "The Coollab editor on port {} did not answer ({error}). It may have closed - start it again, then `instances.list`.",
                    session.port
                )),
            ))
        }
    }
}

/// Which editor to talk to. Explicit: one is used, several must be chosen
/// from, none is said plainly.
fn choose(selected: &mut Option<Session>) -> Result<Session, String> {
    let sessions = running_sessions();
    if let Some(chosen) = selected
        && sessions.iter().any(|session| session.port == chosen.port)
    {
        return Ok(chosen.clone());
    }
    *selected = None;
    match sessions.as_slice() {
        [] => Err("No Coollab editor is running - start Coollab and try again.".to_owned()),
        [only] => Ok(only.clone()),
        several => Err(format!(
            "Several Coollab editors are running; pick one with `instances.select` and its port.\n{}",
            describe_instances(several)
        )),
    }
}

fn forward(session: &Session, message: &Value) -> Result<Value, String> {
    ureq::post(&format!("http://127.0.0.1:{}/mcp", session.port))
        .header("Authorization", &format!("Bearer {}", session.token))
        .send_json(message)
        .map_err(|error| error.to_string())?
        .body_mut()
        .read_json::<Value>()
        .map_err(|error| error.to_string())
}

/// Every editor whose session file names a process that is still alive.
fn running_sessions() -> Vec<Session> {
    let Some(directory) = sessions_directory() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut sessions: Vec<Session> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<Session>(&text).ok())
        .filter(|session| process_is_alive(session.process_id))
        .collect();
    sessions.sort_by_key(|session| session.launched_at_unix_seconds);
    sessions
}

/// Kept in step with `editor/src/command/server/session.rs`.
fn sessions_directory() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
    };
    base.map(|base| base.join("Coollab").join("sessions"))
}

/// A crashed editor leaves its session file behind; the process id tells.
fn process_is_alive(process_id: u32) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {process_id}"), "/NH"])
            .output()
            .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(&process_id.to_string()))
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

fn describe_instances(sessions: &[Session]) -> String {
    if sessions.is_empty() {
        return "No Coollab editor is running.".to_owned();
    }
    sessions
        .iter()
        .map(|session| {
            format!(
                "- port {}: project \"{}\", launched at {} (unix seconds), commit {}, built at {}",
                session.port,
                session.project,
                session.launched_at_unix_seconds,
                session.build["git_commit"].as_str().unwrap_or("?"),
                session.build["built_at_unix_seconds"],
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn own_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "instances.list",
            "description": "The running Coollab editors: port, project, launch time and build. Pick one with instances.select when several are running.",
            "inputSchema": { "type": "object", "properties": {} },
        }),
        json!({
            "name": "instances.select",
            "description": "Which running Coollab editor the other tools talk to, by port.",
            "inputSchema": {
                "type": "object",
                "properties": { "port": { "type": "integer" } },
                "required": ["port"],
            },
        }),
    ]
}

fn initialize_result() -> Value {
    json!({
        "protocolVersion": "2025-06-18",
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "coollab", "version": env!("CARGO_PKG_VERSION") },
    })
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn tool_text(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }] })
}

fn tool_error(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}
