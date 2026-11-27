use super::mcp::McpServer;
use super::{CommandRunner, PROGRESS_INTERVAL, task_event};
use crate::command::{CommandCompletion, CommandOutput, registry::CommandCall};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use serde::Serialize;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use tasks::{TaskId, Tasks};
use tokio::sync::{broadcast, mpsc};
use tokio_stream::wrappers::{BroadcastStream, ReceiverStream};
use tokio_stream::{Stream, StreamExt};

#[derive(Clone)]
struct AppState {
    runner: CommandRunner,
    events: broadcast::Sender<String>,
    tasks: Tasks,
}

pub fn router(
    token: String,
    runner: CommandRunner,
    events: broadcast::Sender<String>,
    tasks: Tasks,
) -> Router {
    let mcp_server = McpServer::new(runner.clone());
    let mcp = StreamableHttpService::new(
        move || Ok(mcp_server.clone()),
        Arc::new(LocalSessionManager::default()),
        // Stateless: the editor keeps nothing per client, and 2026-07-28
        // has no sessions anyway. JSON answers, which `curl` can read.
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true),
    );
    Router::new()
        .route("/command", post(command))
        .route("/events", get(events_stream))
        .nest_service("/mcp", mcp)
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                "the endpoints are POST /command, /mcp and GET /events",
            )
        })
        .with_state(AppState {
            runner,
            events,
            tasks,
        })
        .layer(middleware::from_fn_with_state(
            Arc::<str>::from(token),
            guard,
        ))
}

/// Refuses web pages and callers without the session token, on every route.
async fn guard(State(token): State<Arc<str>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if headers.contains_key(header::ORIGIN) {
        return (
            StatusCode::FORBIDDEN,
            "requests from a web page are refused",
        )
            .into_response();
    }
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let authorized = header(header::AUTHORIZATION.as_str())
        .and_then(|value| value.strip_prefix("Bearer "))
        == Some(&*token)
        || header("x-coollab-token") == Some(&*token);
    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            "missing or wrong token - read it from the session file, see guidelines/editor.md",
        )
            .into_response();
    }
    next.run(request).await
}

/// How `POST /command` answers: the output, or why there is none.
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum CommandAnswer {
    Done {
        result: CommandOutput,
    },
    Unavailable {
        reason: String,
    },
    /// Not run for having nothing to act on: an empty undo stack, an empty
    /// selection.
    NothingToDo {
        reason: String,
    },
    Error {
        error: String,
        /// `user`, `internal` (a bug on our side) or `unsupported`.
        kind: utils::ErrorKind,
        /// What to try, when the error knows.
        fixes: Vec<String>,
        /// For an error that is not the caller's fault, how to report it.
        #[serde(skip_serializing_if = "Option::is_none")]
        hint: Option<&'static str>,
    },
}

/// Runs one command call and answers once its output exists, however long
/// that takes. A client that hangs up drops its handle to the work, which
/// abandons an answer and leaves a job running.
async fn command(State(state): State<AppState>, body: Bytes) -> Response {
    let call = match serde_json::from_slice::<CommandCall>(&body) {
        Ok(call) => call,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                format!("the body is not a command call `{{\"id\": ..., \"args\": ...}}`: {error}"),
            )
                .into_response();
        }
    };
    let failed = |error: utils::Error| CommandAnswer::Error {
        error: error.to_string(),
        kind: error.kind(),
        fixes: error.fixes().to_vec(),
        hint: super::report_hint(error.kind()),
    };
    let answer = match state.runner.run(call).await {
        Ok(CommandCompletion::Done(result)) => CommandAnswer::Done { result },
        Ok(CommandCompletion::Pending(handle)) => match handle.await {
            Ok(result) => CommandAnswer::Done { result },
            Err(error) => failed(error),
        },
        Ok(CommandCompletion::Unavailable { reason }) => CommandAnswer::Unavailable { reason },
        Ok(CommandCompletion::NothingToDo { reason }) => CommandAnswer::NothingToDo { reason },
        Err(error) => failed(error),
    };
    axum::Json(answer).into_response()
}

/// What the editor publishes - commands run, tasks spawned and ended - and
/// the progress of every live task, merged.
async fn events_stream(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // A subscriber that fell behind skips what it missed.
    let published = BroadcastStream::new(state.events.subscribe()).filter_map(Result::ok);
    let events = published
        .merge(task_progress(state.tasks))
        .map(|json| Ok(Event::default().data(json)));
    Sse::new(events).keep_alive(KeepAlive::default())
}

/// A `task_event` for each live task whose progress changed since the last
/// look, looked at every `PROGRESS_INTERVAL` for as long as the subscriber
/// stays: a task advancing a thousand times a second costs one event per
/// look. A task that never reported progress sends none. Read off the
/// registry rather than pushed by the tasks, so a subscriber may hear of a
/// task's progress just after its end (`192-Task System.md`).
fn task_progress(tasks: Tasks) -> impl Stream<Item = String> {
    let (sender, receiver) = mpsc::channel(64);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(PROGRESS_INTERVAL);
        let mut last_seen: HashMap<TaskId, u64> = HashMap::new();
        loop {
            tokio::select! {
                _ = interval.tick() => {}
                // Gone, though nothing changed to tell it with a failed send.
                () = sender.closed() => return,
            }
            let live = tasks.live_progress();
            for (id, revision) in &live {
                if last_seen.get(id).copied().unwrap_or(0) == *revision {
                    continue;
                }
                let Some(info) = tasks.info(*id) else {
                    continue;
                };
                if sender.send(task_event(&info).to_string()).await.is_err() {
                    return;
                }
            }
            last_seen = live.into_iter().collect();
        }
    });
    ReceiverStream::new(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::server::command_runner;
    use axum::body::Body;
    use tower::ServiceExt;

    fn test_router() -> Router {
        router_with_tasks(no_workers())
    }

    fn router_with_tasks(tasks: Tasks) -> Router {
        let (runner, _requests) = command_runner();
        router("secret".to_owned(), runner, broadcast::channel(1).0, tasks)
    }

    fn no_workers() -> Tasks {
        Tasks::new(tasks::Config {
            cpu_workers: 0,
            blocking_workers: 0,
            worker_stack_size: None,
        })
        .unwrap()
    }

    /// Nothing publishes progress: the stream looks at the registry itself.
    #[tokio::test]
    async fn an_events_subscriber_hears_a_live_tasks_progress() {
        let tasks = no_workers();
        let _dummy = tasks
            .spawn(crate::debug_options::DummyTask {
                seconds: 60.0,
                fail: false,
            })
            .unwrap();
        // Its first poll reports a total, then it awaits a slice nobody runs.
        tasks.poll(tasks::Lane::Cpu, &mut (), tasks::Budget::All);
        let response = router_with_tasks(tasks)
            .oneshot(
                Request::get("/events")
                    .header(header::AUTHORIZATION, "Bearer secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let mut body = response.into_body().into_data_stream();
        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(Ok(chunk)) = body.next().await {
                let text = String::from_utf8_lossy(&chunk).into_owned();
                if text.contains("\"progress\"") {
                    return text;
                }
            }
            panic!("the stream ended without a progress event");
        })
        .await
        .expect("a progress event arrives within one look");
        assert!(heard.contains("Dummy task"));
    }

    async fn status_of(request: axum::http::request::Builder) -> StatusCode {
        test_router()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn a_request_without_the_token_is_refused() {
        let status = status_of(Request::post("/command")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let status =
            status_of(Request::post("/command").header(header::AUTHORIZATION, "Bearer wrong"))
                .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    /// Even with the token: a page that got hold of it is still a page.
    #[tokio::test]
    async fn a_request_from_a_web_page_is_refused() {
        let status = status_of(
            Request::post("/command")
                .header(header::AUTHORIZATION, "Bearer secret")
                .header(header::ORIGIN, "https://example.com"),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    /// The JSON-RPC answer to one message posted to `/mcp`, whether it came
    /// back as JSON or as a Server-Sent Event.
    async fn mcp_answer(headers: &[(&str, &str)], message: serde_json::Value) -> serde_json::Value {
        let mut request = Request::post("/mcp")
            .header(header::AUTHORIZATION, "Bearer secret")
            .header(header::HOST, "127.0.0.1:1509")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = test_router()
            .oneshot(request.body(Body::from(message.to_string())).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        let json = body
            .lines()
            .find_map(|line| line.strip_prefix("data:"))
            .unwrap_or(&body);
        serde_json::from_str(json.trim()).unwrap()
    }

    /// 2026-07-28 has no handshake: the first request carries the version.
    #[tokio::test]
    async fn the_newest_protocol_needs_no_initialize() {
        let answer = mcp_answer(
            &[
                ("MCP-Protocol-Version", "2026-07-28"),
                ("Mcp-Method", "tools/list"),
            ],
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/list",
                "params": { "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "0" },
                    "io.modelcontextprotocol/clientCapabilities": {},
                }},
            }),
        )
        .await;
        assert!(
            answer["result"]["tools"]
                .as_array()
                .is_some_and(|tools| !tools.is_empty()),
            "{answer}"
        );
    }

    /// Clients on older revisions still open with `initialize`.
    #[tokio::test]
    async fn the_initialize_handshake_still_works() {
        let answer = mcp_answer(
            &[],
            serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "test", "version": "0" },
                },
            }),
        )
        .await;
        assert_eq!(
            answer["result"]["protocolVersion"], "2025-06-18",
            "{answer}"
        );
    }

    #[tokio::test]
    async fn either_token_header_is_accepted() {
        // Past the guard, a body that is not a command call is the route's 400.
        for request in [
            Request::post("/command").header(header::AUTHORIZATION, "Bearer secret"),
            Request::post("/command").header("X-Coollab-Token", "secret"),
        ] {
            assert_eq!(status_of(request).await, StatusCode::BAD_REQUEST);
        }
    }
}
