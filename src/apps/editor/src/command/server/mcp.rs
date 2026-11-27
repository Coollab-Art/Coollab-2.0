//! MCP on `/mcp`, through `rmcp`: every command is a tool, generated from the
//! registry, so adding a command adds a tool with no change here. `rmcp`
//! speaks the protocol - every revision, with or without `initialize` -
//! and this says what the tools are and what calling one answers.
//!
//! A call whose answer comes later is waited for briefly, then - for a client
//! that supports the Tasks extension - handed back as a task to poll, whose
//! status message is the editor task's progress and whose `tasks/cancel`
//! cancels that task; and otherwise held open until it is done, with a
//! `notifications/progress` per step when the client gave a progress token.
//! See `186-Editor Server on rmcp.md`.

use super::{CommandRunner, PROGRESS_INTERVAL};
use crate::command::{CommandCompletion, CommandOutput, Refusal, Risk, registry};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CancelTaskParams, ContentBlock,
    CreateTaskResult, GetTaskParams, GetTaskResult, Implementation, ListToolsResult,
    PaginatedRequestParams, ProgressNotificationParam, ProgressToken, ServerCapabilities,
    ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{Peer, RequestContext, RoleServer};
use rmcp::task_manager::{TaskExit, TaskManager, TaskOptions};
use rmcp::{ErrorData, ServerHandler};
use serde_json::{Map, Value, json};
use std::time::Duration;
use tasks::{ProgressInfo, TaskHandle};

/// How long a pending answer is waited for before the call becomes a task.
/// Arbitrary: long enough for a frame, short enough not to feel stuck.
const INLINE_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct McpServer {
    runner: CommandRunner,
    /// Shared by every clone: the HTTP service makes one per request.
    tasks: TaskManager,
    inline_wait: Duration,
}

impl McpServer {
    pub fn new(runner: CommandRunner) -> Self {
        Self::with_inline_wait(runner, INLINE_WAIT)
    }

    fn with_inline_wait(runner: CommandRunner, inline_wait: Duration) -> Self {
        Self {
            runner,
            tasks: TaskManager::new(),
            inline_wait,
        }
    }
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tasks()
                .build(),
        )
        .with_server_info(Implementation::new("coollab", env!("CARGO_PKG_VERSION")))
        .with_instructions(editor_session::MCP_INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tools().collect()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools().find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let call = registry::CommandCall {
            id: request.name.into_owned(),
            args: request.arguments.map(Value::Object),
        };
        let mut handle = match self.runner.run(call).await {
            Ok(CommandCompletion::Pending(handle)) => handle,
            completion => return Ok(completion_result(completion).into()),
        };
        tokio::select! {
            output = &mut handle => return Ok(handle_result(output).into()),
            () = tokio::time::sleep(self.inline_wait) => {}
            // Dropping the handle is the cancellation of an answer; a job
            // goes on, and nobody reads it.
            () = context.ct.cancelled() => return Ok(cancelled_result().into()),
        }
        if context
            .client_capabilities()
            .is_some_and(|capabilities| capabilities.supports_tasks())
        {
            // No TTL: the protocol cannot extend one, so any value would fail
            // an export that happens to run longer. The work's lifetime is the
            // editor's to decide, and a client stops it with `tasks/cancel`.
            let options = TaskOptions::new().with_ttl_ms(None);
            let task = self.tasks.spawn(options, move |task| {
                Box::pin(async move {
                    loop {
                        tokio::select! {
                            output = &mut handle => return Ok(handle_result(output)),
                            () = task.cancelled() => {
                                handle.cancel();
                                return Err(TaskExit::Cancelled);
                            }
                            () = tokio::time::sleep(PROGRESS_INTERVAL) => {
                                task.set_status_message(progress_message(&handle.progress()));
                            }
                        }
                    }
                })
            });
            return Ok(CallToolResponse::Task(CreateTaskResult::new(task)));
        }
        // Held open. A client that gave a progress token hears from the work
        // meanwhile, which is also what keeps the call alive past the
        // client's idle timeout (Claude Code: 5 min over HTTP, 30 over stdio).
        let progress_token = context.meta.get_progress_token();
        loop {
            tokio::select! {
                output = &mut handle => return Ok(handle_result(output).into()),
                () = context.ct.cancelled() => return Ok(cancelled_result().into()),
                () = tokio::time::sleep(PROGRESS_INTERVAL) => {
                    if let Some(progress_token) = &progress_token {
                        notify_progress(&context.peer, progress_token, &handle).await;
                    }
                }
            }
        }
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, ErrorData> {
        Ok(GetTaskResult::new(self.tasks.get_task(&request.task_id)?))
    }

    async fn cancel_task(
        &self,
        request: CancelTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.tasks.cancel_task(&request.task_id)
    }
}

/// `notifications/progress` from the task's own progress. A send failure
/// means the client is gone, which the request's cancellation also says.
async fn notify_progress(
    peer: &Peer<RoleServer>,
    progress_token: &ProgressToken,
    handle: &TaskHandle<CommandOutput>,
) {
    let progress = handle.progress();
    let mut notification =
        ProgressNotificationParam::new(progress_token.clone(), progress.done as f64)
            .with_message(progress_message(&progress));
    if let Some(total) = progress.total {
        notification = notification.with_total(total as f64);
    }
    let _ = peer.notify_progress(notification).await;
}

/// "2/4 encoding", or just the status while the total is unknown.
fn progress_message(progress: &ProgressInfo) -> String {
    match progress.total {
        Some(total) => format!("{}/{total} {}", progress.done, progress.status),
        None => progress.status.clone(),
    }
}

/// Every registered command, as an MCP tool. The description is the
/// command's doc comment, via its schema.
fn tools() -> impl Iterator<Item = Tool> {
    registry::REGISTRY.iter().map(|info| {
        let schema = (info.schema)().to_value();
        let description = schema
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        // A command with no arguments has a `null` schema; MCP wants an
        // object schema for every tool.
        let input_schema = match schema {
            Value::Object(schema) if schema.get("type").and_then(Value::as_str) != Some("null") => {
                schema
            }
            _ => Map::from_iter([
                ("type".to_owned(), json!("object")),
                ("properties".to_owned(), json!({})),
            ]),
        };
        // A client runs a read-only tool without asking the user first, and
        // asks before a destructive one - which MCP assumes of every tool
        // that does not say otherwise.
        Tool::new(info.id, description, input_schema).with_annotations(
            ToolAnnotations::new()
                .read_only(info.risk == Risk::ReadOnly)
                .destructive(info.risk == Risk::Destructive)
                // MCP takes a tool that doesn't say as open-world.
                .open_world(info.open_world),
        )
    })
}

/// A failure to run is reported *as the tool's result* with `isError`, as MCP
/// asks, so the model sees the message; a protocol error is only for a
/// malformed request.
fn completion_result(completion: utils::Result<CommandCompletion>) -> CallToolResult {
    match completion {
        Ok(CommandCompletion::Done(output)) => output_result(Ok(output)),
        Ok(CommandCompletion::Unavailable { reason, refusal }) => match refusal {
            Refusal::Blocked => error_result(format!("Cannot run right now: {reason}")),
            // A routine answer, like an empty search: not a failure to act on.
            Refusal::NothingToDo => CallToolResult::success(vec![ContentBlock::text(format!(
                "Nothing to do: {reason}"
            ))]),
        },
        Ok(CommandCompletion::Pending(_)) => error_result(describe_error(&utils::internal_error!(
            "a pending answer was answered as if it were done"
        ))),
        Err(error) => output_result(Err(error)),
    }
}

/// What a command's task answered.
fn handle_result(output: utils::Result<CommandOutput>) -> CallToolResult {
    output_result(output)
}

/// What a command returned, in MCP's content vocabulary: an image goes inline
/// as an image block, everything else as text. A batch's outputs nest, which
/// content blocks cannot, so they come as `structuredContent` - with the same
/// JSON as text too, as MCP asks, for a client that reads only the blocks.
fn output_result(output: utils::Result<CommandOutput>) -> CallToolResult {
    let text = |value: &Value| {
        serde_json::to_string_pretty(value).unwrap_or_else(|error| error.to_string())
    };
    match output {
        Ok(CommandOutput::Nothing) => CallToolResult::success(vec![ContentBlock::text("done")]),
        Ok(CommandOutput::Node(id)) => {
            CallToolResult::success(vec![ContentBlock::text(text(&json!({ "node": id })))])
        }
        Ok(CommandOutput::Json(value)) => {
            CallToolResult::success(vec![ContentBlock::text(text(&value))])
        }
        Ok(CommandOutput::Image(png)) => {
            use base64::Engine;
            CallToolResult::success(vec![ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(png),
                "image/png",
            )])
        }
        Ok(output @ CommandOutput::Batch(_)) => match serde_json::to_value(&output) {
            Ok(outputs) => CallToolResult::structured(json!({ "outputs": outputs })),
            Err(error) => error_result(error.to_string()),
        },
        Err(error) => error_result(describe_error(&error)),
    }
}

/// The error as an agent reads it: everything `details` says, and whose
/// fault it is.
fn describe_error(error: &utils::Error) -> String {
    let mut text = error.details();
    if let Some(hint) = super::report_hint(error.kind()) {
        text.push_str(hint);
    }
    text
}

fn error_result(text: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text)])
}

fn cancelled_result() -> CallToolResult {
    error_result("cancelled".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::server::{ServerRequest, command_runner};
    use rmcp::model::{ClientCapabilities, ClientConfig, ResultType, TaskPayload, TaskStatus};
    use rmcp::service::RunningService;
    use rmcp::{RoleClient, ServiceExt};
    use std::sync::mpsc::Receiver;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Tasks, UserCancel,
        Visibility, WhenUnwanted,
    };
    use tokio::sync::oneshot;
    use utils::user_error;

    /// What answers a watched call: dropped once the task is cancelled.
    type Watched = oneshot::Sender<CommandOutput>;

    /// How the fake UI answers a call.
    enum Answer {
        Now(utils::Result<CommandCompletion>),
        /// `Pending`, answered with this output after the delay.
        Later(Duration, CommandOutput),
        /// `Pending`, and the sender handed to the test to watch.
        Watched(std::sync::mpsc::Sender<Watched>),
    }

    /// A pending answer as the fake UI makes one: waits for `delay`, then
    /// for the test's sender if it holds one.
    #[derive(Debug)]
    struct LateAnswer {
        delay: Duration,
        output: Option<CommandOutput>,
        watched: Option<oneshot::Receiver<CommandOutput>>,
    }

    impl Task for LateAnswer {
        type Output = CommandOutput;
        fn name(&self) -> String {
            "late answer".to_owned()
        }
        fn family(&self) -> Family {
            Family::Awaited
        }
        fn lane(&self) -> Lane {
            Lane::Cpu
        }
        fn deadline(&self) -> Option<Duration> {
            None
        }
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
        async fn run(self, task: TaskContext) -> utils::Result<CommandOutput> {
            let delay = self.delay;
            task.blocking(move || std::thread::sleep(delay)).await?;
            match (self.output, self.watched) {
                (Some(output), _) => Ok(output),
                (None, Some(watched)) => Ok(watched.await?),
                (None, None) => Err(user_error!("nothing to answer")),
            }
        }
    }

    /// Answers every request the way `answer` says, on a thread of its own,
    /// as the UI does between frames; a pending answer is a task on its
    /// own `Tasks`.
    fn fake_ui(
        requests: Receiver<ServerRequest>,
        answer: impl Fn(&str) -> Answer + Send + 'static,
    ) {
        std::thread::Builder::new()
            .name("fake UI".into())
            .spawn(move || {
                let tasks = Tasks::new(tasks::Config {
                    cpu_workers: 1,
                    blocking_workers: 1,
                    worker_stack_size: None,
                })
                .unwrap();
                for ServerRequest { call, reply } in requests {
                    match answer(&call.id) {
                        Answer::Now(completion) => reply.send(completion),
                        Answer::Later(delay, output) => {
                            let handle = tasks
                                .spawn(LateAnswer {
                                    delay,
                                    output: Some(output),
                                    watched: None,
                                })
                                .unwrap();
                            reply.send(Ok(CommandCompletion::Pending(handle)));
                        }
                        Answer::Watched(watch) => {
                            let (sender, receiver) = oneshot::channel();
                            let handle = tasks
                                .spawn(LateAnswer {
                                    delay: Duration::ZERO,
                                    output: None,
                                    watched: Some(receiver),
                                })
                                .unwrap();
                            reply.send(Ok(CommandCompletion::Pending(handle)));
                            let _ = watch.send(sender);
                        }
                    }
                }
            })
            .unwrap();
    }

    /// An in-process client of a server whose UI answers as `answer` says.
    async fn connect(
        supports_tasks: bool,
        answer: impl Fn(&str) -> Answer + Send + 'static,
    ) -> RunningService<RoleClient, ClientConfig> {
        let (runner, requests) = command_runner();
        fake_ui(requests, answer);
        let server = McpServer::with_inline_wait(runner, Duration::from_secs(1));
        let (server_transport, client_transport) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            if let Ok(service) = server.serve(server_transport).await {
                let _ = service.waiting().await;
            }
        });
        let capabilities = if supports_tasks {
            ClientCapabilities::builder().enable_tasks().build()
        } else {
            ClientCapabilities::default()
        };
        ClientConfig::new(capabilities, Implementation::from_build_env())
            .serve(client_transport)
            .await
            .unwrap()
    }

    async fn call(
        client: &RunningService<RoleClient, ClientConfig>,
        name: &str,
    ) -> CallToolResponse {
        client
            .call_tool_once(CallToolRequestParams::new(name.to_owned()))
            .await
            .unwrap()
    }

    fn completed(response: CallToolResponse) -> CallToolResult {
        match response {
            CallToolResponse::Complete(result) => result,
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    fn done(output: CommandOutput) -> Answer {
        Answer::Now(Ok(CommandCompletion::Done(output)))
    }

    #[tokio::test]
    async fn every_command_is_listed_as_a_tool_with_an_object_schema() {
        let client = connect(false, |_| done(CommandOutput::Nothing)).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), registry::REGISTRY.len());
        for tool in tools {
            assert_eq!(
                tool.input_schema.get("type"),
                Some(&json!("object")),
                "{}",
                tool.name
            );
            assert!(tool.description.is_some_and(|text| !text.is_empty()));
        }
    }

    /// The model must see why a call did not run, as the tool's own result.
    #[tokio::test]
    async fn an_unavailable_command_is_a_tool_error_not_a_protocol_error() {
        let client = connect(false, |_| {
            Answer::Now(Ok(CommandCompletion::Unavailable {
                reason: "the project is still opening".to_owned(),
                refusal: Refusal::Blocked,
            }))
        })
        .await;
        let result = completed(call(&client, "history.undo").await);
        assert_eq!(result.is_error, Some(true));
    }

    /// Nothing to act on is a routine answer, which the model still reads.
    #[tokio::test]
    async fn nothing_to_do_is_a_result_not_a_tool_error() {
        let client = connect(false, |_| {
            Answer::Now(Ok(CommandCompletion::Unavailable {
                reason: "nothing to undo".to_owned(),
                refusal: Refusal::NothingToDo,
            }))
        })
        .await;
        let result = completed(call(&client, "history.undo").await);
        assert_ne!(result.is_error, Some(true));
    }

    #[tokio::test]
    async fn an_image_comes_back_inline() {
        let client = connect(false, |_| done(CommandOutput::Image(vec![1, 2, 3]))).await;
        let result = completed(call(&client, "preview.screenshot").await);
        let image = result.content[0].as_image().expect("an image block");
        assert_eq!(image.mime_type, "image/png");
    }

    /// Nested batches keep their shape, which flat content blocks could not.
    #[tokio::test]
    async fn a_batch_answers_its_outputs_nested() {
        let client = connect(false, |_| {
            done(CommandOutput::Batch(vec![
                CommandOutput::Nothing,
                CommandOutput::Batch(vec![CommandOutput::Json(json!(1))]),
            ]))
        })
        .await;
        let result = completed(call(&client, "history.batch").await);
        assert_eq!(
            result.structured_content,
            Some(json!({ "outputs": [null, [{ "value": 1 }]] }))
        );
    }

    /// A screenshot is ready a frame later: a plain answer, not a task, even
    /// for a client that could poll one.
    #[tokio::test]
    async fn a_quick_pending_answer_comes_back_directly() {
        let client = connect(true, |_| {
            Answer::Later(Duration::ZERO, CommandOutput::Image(vec![1]))
        })
        .await;
        let result = completed(call(&client, "window.screenshot").await);
        assert!(result.content[0].as_image().is_some());
    }

    #[tokio::test]
    async fn a_slow_answer_becomes_a_task_for_a_client_that_supports_them() {
        let client = connect(true, |_| {
            Answer::Later(Duration::from_secs(2), CommandOutput::Nothing)
        })
        .await;
        let CallToolResponse::Task(created) = call(&client, "window.screenshot").await else {
            panic!("expected a task");
        };
        assert_eq!(created.result_type, ResultType::TASK);
        let task = loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let task = client
                .peer()
                .get_task(GetTaskParams::new(created.task.task_id.clone()))
                .await
                .unwrap()
                .task;
            if task.status().is_terminal() {
                break task;
            }
        };
        assert_eq!(task.status(), TaskStatus::Completed);
        assert!(matches!(task.payload, TaskPayload::Completed { .. }));
    }

    #[tokio::test]
    async fn a_slow_answer_is_held_open_for_a_client_without_tasks() {
        let client = connect(false, |_| {
            Answer::Later(Duration::from_secs(2), CommandOutput::Image(vec![1]))
        })
        .await;
        let result = completed(call(&client, "window.screenshot").await);
        assert!(result.content[0].as_image().is_some());
    }

    /// Cancelling the task is what tells the work nobody wants it any more.
    #[tokio::test]
    async fn a_cancelled_task_abandons_its_work() {
        let (watch, senders) = std::sync::mpsc::channel();
        let client = connect(true, move |_| Answer::Watched(watch.clone())).await;
        let CallToolResponse::Task(created) = call(&client, "window.screenshot").await else {
            panic!("expected a task");
        };
        let sender = senders.recv().unwrap();
        assert!(!sender.is_closed());
        client
            .peer()
            .cancel_task(CancelTaskParams::new(created.task.task_id.clone()))
            .await
            .unwrap();
        // The editor's task is cancelled, which drops what it was awaiting.
        tokio::time::timeout(Duration::from_secs(5), async {
            while !sender.is_closed() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the work was never abandoned");
    }
}
