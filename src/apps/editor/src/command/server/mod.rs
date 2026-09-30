//! The editor's local HTTP server: how a script, an agent or an MCP client
//! drives the running editor. Native only - nothing above this module may
//! depend on it, so the editor can still be built for a browser one day.
//!
//! One blocking thread owns the listener. A request is handed to the UI
//! thread over a channel and answered once the UI has run it, inside the
//! frame like every other command - or, for a window capture, once the next
//! frame is painted; the listener waits meanwhile, which for a local caller is
//! a frame or two of latency. The thread wakes a few times
//! a second to fan events out over Server-Sent Events to every subscriber -
//! never a thread per subscriber - and is otherwise parked, so this is not
//! worth an async runtime.
//!
//! Guards, per the MCP specification's advice for local servers: bound to
//! `127.0.0.1`; any request carrying an `Origin` header is refused, since a
//! browser always sends one cross-origin; and every request must carry the
//! session token, which the editor writes to a file only the user can read.
//! That token is the security boundary - a caller that has it is a process
//! running as the user, which could do anything the commands can already.
//! Why HTTP, why this shape: `178-Editor HTTP and MCP.md`.

pub mod mcp;

use super::{CommandOutcome, ServerInfo, registry::CommandCall};
use editor_session::{SessionFile, SessionRecord};
use serde::Serialize;
use serde_json::Value;
use std::io::Write;
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
use std::time::Duration;
use tiny_http::{Header, Method, Response, StatusCode};
use utils::Result;

/// The first port tried. Not a popular one that other tools squat on, and
/// not in the OS's ephemeral range (49152-65535), where a fixed listener can
/// lose a race against an unrelated outbound connection. If taken, the next
/// ports up are tried - a second editor simply lands on 1510.
pub const DEFAULT_PORT: u16 = 1509;
const PORTS_TRIED: u16 = 50;

/// How long the listener waits for the UI to answer one request. A frame is
/// milliseconds; a compile can take a second or two.
const UI_ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

pub struct Server {
    info: ServerInfo,
    requests: Receiver<ServerRequest>,
    events: Sender<String>,
    /// Removed from the session directory when the server is dropped, so a
    /// client does not find an editor that is gone.
    _session_file: SessionFile,
}

/// What a client asked, waiting for the UI to answer it.
pub struct ServerRequest {
    kind: RequestKind,
    respond: SyncSender<ServerResponse>,
}

pub enum RequestKind {
    /// `POST /command`: one command call.
    Command(CommandCall),
    /// `POST /mcp`: one JSON-RPC message.
    Mcp(Value),
}

/// The UI's answer to one request.
pub struct ServerResponse {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: &'static str,
}

impl ServerResponse {
    pub fn json(status: u16, body: &impl Serialize) -> Self {
        match serde_json::to_vec(body) {
            Ok(body) => Self {
                status,
                body,
                content_type: "application/json",
            },
            // Our own answer types always serialize; if one does not, the client
            // must hear about it rather than get an empty 200.
            Err(error) => Self {
                status: 500,
                body: format!("could not serialize the answer: {error}").into_bytes(),
                content_type: "text/plain",
            },
        }
    }

    /// A JSON-RPC notification gets no body back, only an acknowledgement.
    pub fn accepted() -> Self {
        Self {
            status: 202,
            body: Vec::new(),
            content_type: "text/plain",
        }
    }
}

/// How the UI answers `POST /command`: the outcome, or why it failed.
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CommandAnswer {
    Done { result: super::CommandOutput },
    Unavailable { reason: String },
    Error { error: String },
}

impl From<Result<CommandOutcome>> for CommandAnswer {
    fn from(outcome: Result<CommandOutcome>) -> Self {
        match outcome {
            Ok(CommandOutcome::Done(result)) => CommandAnswer::Done { result },
            Ok(CommandOutcome::Unavailable { reason }) => CommandAnswer::Unavailable { reason },
            Err(error) => CommandAnswer::Error {
                error: error.to_string(),
            },
        }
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
    pub fn start(preferred_port: u16, project: &str) -> Result<Self> {
        let (listener, port) = bind(preferred_port)?;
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
        let (request_sender, requests) = sync_channel(64);
        let (events, event_receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("coollab-http".to_owned())
            .spawn(move || listen(listener, token, request_sender, event_receiver))
            .map_err(|error| format!("could not start the HTTP server thread: {error}"))?;
        Ok(Self {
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

    /// Everything clients have asked since last frame. Answer each with its
    /// `respond`; a request left unanswered times out on the client's side.
    pub fn take_requests(&self) -> Vec<ServerRequest> {
        self.requests.try_iter().collect()
    }

    /// Sends one event to every `GET /events` subscriber.
    pub fn publish(&self, event: &impl Serialize) {
        if let Ok(json) = serde_json::to_string(event) {
            // A closed channel means the server thread is gone; nothing to do.
            let _ = self.events.send(json);
        }
    }
}

impl ServerRequest {
    /// The question, and what answers it.
    pub fn into_parts(self) -> (RequestKind, PendingAnswer) {
        (self.kind, PendingAnswer(self.respond))
    }
}

/// A client waiting for its answer.
pub struct PendingAnswer(SyncSender<ServerResponse>);

impl PendingAnswer {
    pub fn respond(self, response: ServerResponse) {
        // The listener gave up waiting: nobody to answer any more.
        let _ = self.0.send(response);
    }

    /// Keeps the client waiting for a window capture, answered in the
    /// protocol it asked in.
    pub fn await_window_capture(self, protocol: Protocol) -> AwaitingWindowCapture {
        AwaitingWindowCapture {
            answer: self,
            protocol,
        }
    }
}

/// Which endpoint a request came in on, so a late answer is written in its
/// vocabulary.
pub enum Protocol {
    Command,
    Mcp { id: Value },
}

/// A client whose command answered `CommandOutput::PendingWindowCapture`,
/// waiting for the frame to be painted.
pub struct AwaitingWindowCapture {
    answer: PendingAnswer,
    protocol: Protocol,
}

impl AwaitingWindowCapture {
    /// `png` is the painted window, or why it could not be captured.
    pub fn respond(self, png: Result<Vec<u8>>) {
        let outcome = png.map(|png| CommandOutcome::Done(super::CommandOutput::Image(png)));
        let response = match self.protocol {
            Protocol::Command => ServerResponse::json(200, &CommandAnswer::from(outcome)),
            Protocol::Mcp { id } => ServerResponse::json(200, &mcp::tool_call_answer(id, outcome)),
        };
        self.answer.respond(response);
    }
}

fn bind(preferred_port: u16) -> Result<(tiny_http::Server, u16)> {
    let mut last_error = None;
    for port in preferred_port..preferred_port.saturating_add(PORTS_TRIED) {
        match tiny_http::Server::http(("127.0.0.1", port)) {
            Ok(listener) => return Ok((listener, port)),
            Err(error) => last_error = Some(error),
        }
    }
    Err(format!(
        "no free port between {preferred_port} and {} for the HTTP server - pass --port to pick another range: {}",
        preferred_port.saturating_add(PORTS_TRIED),
        last_error.map(|error| error.to_string()).unwrap_or_default()
    )
    .into())
}

/// 32 random bytes, hex.
fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("could not draw a session token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

/// The listener thread: accepts requests, hands the ones that need the UI
/// over and waits for the answer, keeps `GET /events` subscribers and fans
/// events out to them between requests.
fn listen(
    listener: tiny_http::Server,
    token: String,
    requests: SyncSender<ServerRequest>,
    events: Receiver<String>,
) {
    let mut subscribers: Vec<Box<dyn Write + Send>> = Vec::new();
    loop {
        match listener.recv_timeout(Duration::from_millis(50)) {
            Ok(Some(request)) => handle(request, &token, &requests, &mut subscribers),
            Ok(None) => {}
            Err(error) => {
                tracing::error!("the HTTP server stopped: {error}");
                return;
            }
        }
        for event in events.try_iter() {
            // A subscriber whose write fails has gone away.
            subscribers.retain_mut(|subscriber| {
                write!(subscriber, "data: {event}\n\n")
                    .and_then(|_| subscriber.flush())
                    .is_ok()
            });
        }
    }
}

fn handle(
    mut request: tiny_http::Request,
    token: &str,
    requests: &SyncSender<ServerRequest>,
    subscribers: &mut Vec<Box<dyn Write + Send>>,
) {
    let header = |name: &'static str| -> Option<String> {
        request
            .headers()
            .iter()
            .find(|header| header.field.equiv(name))
            .map(|header| header.value.as_str().to_owned())
    };
    if header("Origin").is_some() {
        respond_text(request, 403, "requests from a web page are refused");
        return;
    }
    let authorized = header("Authorization")
        .is_some_and(|value| value == format!("Bearer {token}"))
        || header("X-Coollab-Token").is_some_and(|value| value == token);
    if !authorized {
        respond_text(
            request,
            401,
            "missing or wrong token - read it from the session file, see guidelines/editor.md",
        );
        return;
    }

    match (request.method(), request.url()) {
        (Method::Get, "/events") => {
            // The raw stream, to keep writing to for as long as the client
            // listens. tiny_http writes nothing itself from here on.
            let mut writer = request.into_writer();
            let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\n";
            if writer
                .write_all(headers.as_bytes())
                .and_then(|_| writer.flush())
                .is_ok()
            {
                subscribers.push(writer);
            }
        }
        (Method::Post, "/command") => {
            let body = read_body(&mut request);
            match serde_json::from_slice::<CommandCall>(&body) {
                Ok(call) => ask_ui(request, RequestKind::Command(call), requests),
                Err(error) => respond_text(
                    request,
                    400,
                    &format!(
                        "the body is not a command call `{{\"id\": ..., \"args\": ...}}`: {error}"
                    ),
                ),
            }
        }
        (Method::Post, "/mcp") => {
            let body = read_body(&mut request);
            match serde_json::from_slice::<Value>(&body) {
                Ok(message) => ask_ui(request, RequestKind::Mcp(message), requests),
                Err(error) => respond_text(request, 400, &format!("the body is not JSON: {error}")),
            }
        }
        _ => respond_text(
            request,
            404,
            "the endpoints are POST /command, POST /mcp and GET /events",
        ),
    }
}

fn read_body(request: &mut tiny_http::Request) -> Vec<u8> {
    let mut body = Vec::new();
    // A truncated body shows up as a parse error next, with a better message
    // than an I/O error here would give.
    let _ = request.as_reader().read_to_end(&mut body);
    body
}

/// Hands the request to the UI and answers with what it says.
fn ask_ui(request: tiny_http::Request, kind: RequestKind, requests: &SyncSender<ServerRequest>) {
    let (respond, answer) = sync_channel(1);
    if requests.send(ServerRequest { kind, respond }).is_err() {
        respond_text(request, 503, "the editor is shutting down");
        return;
    }
    match answer.recv_timeout(UI_ANSWER_TIMEOUT) {
        Ok(response) => {
            let tiny = Response::new(
                StatusCode(response.status),
                content_type_header(response.content_type)
                    .into_iter()
                    .collect(),
                std::io::Cursor::new(response.body.clone()),
                Some(response.body.len()),
                None,
            );
            let _ = request.respond(tiny);
        }
        Err(_) => respond_text(request, 504, "the editor did not answer in time"),
    }
}

fn respond_text(request: tiny_http::Request, status: u16, text: &str) {
    let mut response = Response::from_string(text).with_status_code(StatusCode(status));
    if let Some(header) = content_type_header("text/plain") {
        response = response.with_header(header);
    }
    let _ = request.respond(response);
}

fn content_type_header(content_type: &str) -> Option<Header> {
    Header::from_bytes("Content-Type", content_type).ok()
}
