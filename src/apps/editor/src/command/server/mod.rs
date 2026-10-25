//! The editor's local HTTP server: how a script, an agent or an MCP client
//! drives the running editor. Native only - nothing above this module may
//! depend on it, so the editor can still be built for a browser one day.
//!
//! One thread runs a single-threaded tokio runtime serving `axum`: `POST
//! /command`, `GET /events` (Server-Sent Events) and `/mcp`, which is `rmcp`'s
//! Streamable HTTP service. A command call is handed to the UI thread over a
//! channel and run there, inside the frame like every other command; the
//! request waits for the answer - a frame or two for a local caller. A command
//! that answers later (`CommandCompletion::Pending`) hands back the handle of
//! the task that answers it, awaited here without holding the UI up; a client
//! that goes away drops the handle, which ends an answer nobody waits for and
//! leaves a job running, and `tasks/cancel` over MCP cancels the task itself.
//!
//! Guards, per the MCP specification's advice for local servers: bound to
//! `127.0.0.1`; any request carrying an `Origin` header is refused, since a
//! browser always sends one cross-origin; and every request must carry the
//! session token, which the editor writes to a file only the user can read.
//! That token is the security boundary - a caller that has it is a process
//! running as the user, which could do anything the commands can already.
//! Why HTTP, why this shape: `178-Editor HTTP and MCP.md`; why async and
//! `rmcp`: `186-Editor Server on rmcp.md`.

mod http;
pub mod mcp;

use super::{CommandCompletion, Reply, ServerInfo, registry::CommandCall};
use editor_session::{SessionFile, SessionRecord};
use serde::Serialize;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tasks::{TaskInfo, Tasks};
use tokio::sync::broadcast;
use utils::{Error, Result, ResultExt, internal_error, user_error};

/// The first port tried. Not a popular one that other tools squat on, and
/// not in the OS's ephemeral range (49152-65535), where a fixed listener can
/// lose a race against an unrelated outbound connection. If taken, the next
/// ports up are tried - a second editor simply lands on 1510.
pub const DEFAULT_PORT: u16 = 1509;
const PORTS_TRIED: u16 = 50;

/// How long a request waits for the UI to run its command. A frame is
/// milliseconds; a compile can take a second or two. Waiting for a pending
/// answer afterwards is not bounded by this.
const UI_ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// How often a task's progress is looked at for a client following it: an
/// MCP call waiting on it, a `GET /events` subscriber.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

pub struct Server {
    info: ServerInfo,
    requests: Receiver<ServerRequest>,
    events: broadcast::Sender<String>,
    /// Why the server thread stopped, if it did, for the UI thread to
    /// report.
    failure: Arc<Mutex<Option<Error>>>,
    /// Removed from the session directory when the server is dropped, so a
    /// client does not find an editor that is gone.
    _session_file: SessionFile,
}

/// A command call from a client, waiting for the UI to run it.
pub struct ServerRequest {
    pub call: CommandCall,
    pub reply: Reply,
}

/// Runs a command call on the UI thread, from the server's.
#[derive(Clone)]
pub struct CommandRunner(Sender<ServerRequest>);

pub fn command_runner() -> (CommandRunner, Receiver<ServerRequest>) {
    let (sender, receiver) = channel();
    (CommandRunner(sender), receiver)
}

impl CommandRunner {
    /// How the UI answered. A `Pending` completion is the caller's to await.
    pub async fn run(&self, call: CommandCall) -> Result<CommandCompletion> {
        let (reply, answer) = Reply::new();
        if self.0.send(ServerRequest { call, reply }).is_err() {
            return Err(user_error!("the editor is shutting down").fix("start it again"));
        }
        match tokio::time::timeout(UI_ANSWER_TIMEOUT, answer).await {
            Ok(Ok(completion)) => completion,
            Ok(Err(_)) => Err(internal_error!(
                "the UI dropped a request without answering it"
            )),
            Err(_) => Err(user_error!("the editor did not answer in time")
                .fix("it may be busy compiling or frozen; try again")),
        }
    }
}

/// What an agent should do about an error that is not its request's fault:
/// report it, with its user's consent. `None` for a user error.
fn report_hint(kind: utils::ErrorKind) -> Option<&'static str> {
    match kind {
        utils::ErrorKind::User => None,
        utils::ErrorKind::Internal => Some(
            "This is a bug in Coollab, not in your request. Prepare a bug report with `feedback.preview` (`about` set to this error), show it to your user, and send it with `feedback.send` if they agree.",
        ),
        utils::ErrorKind::Unsupported => Some(
            "Coollab does not support this yet. If your user wants it, prepare feedback asking for it with `feedback.preview` (`kind: feedback`), show it to them, and send it with `feedback.send` if they agree.",
        ),
    }
}

/// When this executable was linked, from its own modification time. Read at
/// run time rather than stamped in at build time: a build script that emits any
/// `rerun-if-changed` stops re-running on ordinary source changes, so a
/// baked-in timestamp reports the build *before* the one you are running -
/// exactly the mistake `process.status` exists to catch.
fn executable_built_at_unix_seconds() -> Option<u64> {
    std::fs::metadata(std::env::current_exe().ok()?)
        .and_then(|metadata| metadata.modified())
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs())
}

impl Server {
    /// Binds the first free port from `preferred_port` up, writes the session
    /// file, and starts listening. `project` names the document in the session
    /// file, for a client choosing between several editors.
    pub fn start(preferred_port: u16, project: &str, tasks: Tasks) -> Result<Self> {
        let (listener, port) = bind(preferred_port)?;
        listener
            .set_nonblocking(true)
            .context("could not configure the HTTP listener")?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("could not start the HTTP server's runtime")?;
        let token = random_token()?;
        let launched_at_unix_seconds = unix_now();
        let executable_built_at_unix_seconds = executable_built_at_unix_seconds();
        let session_file = SessionFile::write(&SessionRecord {
            port,
            token: token.clone(),
            process_id: std::process::id(),
            project: project.to_owned(),
            launched_at_unix_seconds,
            build: super::commands::process::build_identity(executable_built_at_unix_seconds),
        })?;
        let (runner, requests) = command_runner();
        // Enough for a burst of commands; a subscriber further behind than
        // this misses the oldest events rather than holding the editor up.
        let (events, _) = broadcast::channel(256);
        let router = http::router(token, runner, events.clone(), tasks);
        let failure = Arc::new(Mutex::new(None));
        let thread_failure = failure.clone();
        std::thread::Builder::new()
            .name("coollab-http".to_owned())
            .spawn(move || {
                runtime.block_on(async move {
                    let served = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => axum::serve(listener, router).await,
                        Err(error) => Err(error),
                    };
                    if let Err(error) = served.context("the HTTP server stopped") {
                        *utils::lock(&thread_failure) = Some(error);
                    }
                });
            })
            .context("could not start the HTTP server thread")?;
        Ok(Self {
            failure,
            info: ServerInfo {
                port,
                launched_at_unix_seconds,
                executable_built_at_unix_seconds,
            },
            requests,
            events,
            _session_file: session_file,
        })
    }

    pub fn info(&self) -> ServerInfo {
        self.info
    }

    /// Why the server stopped, once, if it did.
    pub fn take_failure(&self) -> Option<Error> {
        utils::lock(&self.failure).take()
    }

    /// Every command clients have sent since last frame. Answer each with its
    /// `reply`; a request left unanswered times out on the client's side.
    pub fn take_requests(&self) -> Vec<ServerRequest> {
        self.requests.try_iter().collect()
    }

    /// Sends one event to every `GET /events` subscriber.
    pub fn publish(&self, event: &impl Serialize) {
        self.publisher().publish(event);
    }

    /// What publishes from another thread: the task system's event hook.
    pub fn publisher(&self) -> EventPublisher {
        EventPublisher(self.events.clone())
    }
}

/// A task as `GET /events` describes it, whether it started, ended or
/// progressed.
pub fn task_event(info: &TaskInfo) -> serde_json::Value {
    serde_json::json!({
        "task": info.id.0,
        "name": info.name,
        "state": info.state,
        "progress": info.progress,
        "error": info.error,
    })
}

/// Sends events to every `GET /events` subscriber, from any thread.
#[derive(Clone)]
pub struct EventPublisher(broadcast::Sender<String>);

impl EventPublisher {
    pub fn publish(&self, event: &impl Serialize) {
        if let Ok(json) = serde_json::to_string(event) {
            // An error only means nobody is subscribed.
            let _ = self.0.send(json);
        }
    }
}

fn bind(preferred_port: u16) -> Result<(std::net::TcpListener, u16)> {
    let mut last_error = None;
    for port in preferred_port..preferred_port.saturating_add(PORTS_TRIED) {
        match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => return Ok((listener, port)),
            Err(error) => last_error = Some(error),
        }
    }
    let error = user_error!(
        "no free port between {preferred_port} and {} for the HTTP server",
        preferred_port.saturating_add(PORTS_TRIED)
    );
    Err(match last_error {
        Some(last) => Error::from(last).context(error.message().to_owned()),
        None => error,
    })
}

/// 32 random bytes, hex.
fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).context("could not draw a session token")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}
