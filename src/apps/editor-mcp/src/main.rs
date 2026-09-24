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

use editor_session::SessionRecord;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn main() {
    let mut selected: Option<SessionRecord> = None;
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
fn answer(message: &Value, selected: &mut Option<SessionRecord>) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let tool = (method == "tools/call")
        .then(|| params.get("name").and_then(Value::as_str))
        .flatten();

    // The two tools that are the shim's own.
    match tool {
        Some("instances.list") => {
            return Some(result(
                id,
                match running_sessions() {
                    Ok(sessions) => tool_text(&describe_instances(&sessions)),
                    Err(reason) => tool_error(&reason),
                },
            ));
        }
        Some("instances.select") => {
            let port = params["arguments"]["port"].as_u64();
            let sessions = match running_sessions() {
                Ok(sessions) => sessions,
                Err(reason) => return Some(result(id, tool_error(&reason))),
            };
            return Some(
                match sessions
                    .iter()
                    .find(|session| Some(u64::from(session.port)) == port)
                {
                    Some(session) => {
                        *selected = Some(session.clone());
                        result(
                            id,
                            tool_text(&format!("Selected the editor on port {}.", session.port)),
                        )
                    }
                    None => result(
                        id,
                        tool_error(&format!(
                            "No running editor on that port.\n{}",
                            describe_instances(&sessions)
                        )),
                    ),
                },
            );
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
fn choose(selected: &mut Option<SessionRecord>) -> Result<SessionRecord, String> {
    let sessions = running_sessions()?;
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

fn forward(session: &SessionRecord, message: &Value) -> Result<Value, String> {
    ureq::post(&format!("http://127.0.0.1:{}/mcp", session.port))
        .header("Authorization", &format!("Bearer {}", session.token))
        .send_json(message)
        .map_err(|error| error.to_string())?
        .body_mut()
        .read_json::<Value>()
        .map_err(|error| error.to_string())
}

/// The running editors, oldest first, with any failure to read the session
/// directory as the sentence a tool result carries.
fn running_sessions() -> Result<Vec<SessionRecord>, String> {
    editor_session::running_sessions().map_err(|error| error.to_string())
}

fn describe_instances(sessions: &[SessionRecord]) -> String {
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
                session.build.git_commit,
                session
                    .build
                    .built_at_unix_seconds
                    .map_or("an unknown time".to_owned(), |seconds| format!(
                        "{seconds} (unix seconds)"
                    )),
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
