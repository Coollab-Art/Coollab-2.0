//! The MCP server the client sees: the shim's own tools, and every other
//! call forwarded to the chosen editor.

use crate::instances::{choose, describe_instances, running_sessions};
use editor_session::SessionRecord;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, CancelTaskParams, ClientCapabilities,
    ClientConfig, ContentBlock, CreateTaskResult, GetTaskParams, GetTaskResult, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, SubscriptionFilter,
    TaskPayload, Tool,
};
use rmcp::service::{
    Peer, RequestContext, RoleClient, RoleServer, RunningService, SubscriptionContext,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::{Map, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct Shim {
    /// The editor `instances.select` named, if any.
    selected: Arc<Mutex<Option<SessionRecord>>>,
    /// One client per editor talked to, by process id: a port outlives its
    /// editor, and the one that takes it next has another token.
    editors: Arc<tokio::sync::Mutex<HashMap<u32, RunningService<RoleClient, ClientConfig>>>>,
    /// Which editor (by process id) runs each task handed to the client,
    /// since the selection may have moved on by the time the client polls it.
    task_editors: Arc<Mutex<HashMap<String, u32>>>,
    /// Fires when the tools the client sees may have changed.
    tools_changed: broadcast::Sender<()>,
}

impl Shim {
    pub fn new() -> Self {
        Self {
            selected: Arc::default(),
            editors: Arc::default(),
            task_editors: Arc::default(),
            tools_changed: broadcast::channel(16).0,
        }
    }

    /// For a 2026-07-28 client, which hears of it through `listen`.
    pub fn notify_tools_changed(&self) {
        // An error only means no client is listening.
        let _ = self.tools_changed.send(());
    }

    /// The editor the tools talk to, connected. The error is the sentence the
    /// tool result carries.
    async fn chosen_editor(&self) -> Result<(SessionRecord, Peer<RoleClient>), String> {
        let sessions = running_sessions()?;
        let session = {
            let mut selected = lock(&self.selected);
            choose(&sessions, &mut selected)?
        };
        let peer = self.connected_editor(&session).await?;
        Ok((session, peer))
    }

    /// The editor that runs a task, connected - whichever is selected now.
    async fn editor_of_process(&self, process_id: u32) -> Result<Peer<RoleClient>, String> {
        let sessions = running_sessions()?;
        let Some(session) = sessions
            .iter()
            .find(|session| session.process_id == process_id)
        else {
            return Err(
                "The Coollab editor that ran this task is no longer running, and its task went with it."
                    .to_owned(),
            );
        };
        self.connected_editor(session).await
    }

    async fn connected_editor(&self, session: &SessionRecord) -> Result<Peer<RoleClient>, String> {
        let mut editors = self.editors.lock().await;
        if let Some(client) = editors.get(&session.process_id)
            && !client.is_closed()
        {
            return Ok(client.peer().clone());
        }
        let transport = StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(format!(
                "http://127.0.0.1:{}/mcp",
                session.port
            ))
            .auth_header(session.token.clone()),
        );
        let client = ClientConfig::new(
            // Tasks are forwarded as they are, or waited for here for a
            // client that cannot poll them.
            ClientCapabilities::builder().enable_tasks().build(),
            Implementation::new("coollab-mcp", env!("CARGO_PKG_VERSION")),
        )
        .serve(transport)
        .await
        .map_err(|error| did_not_answer(session.port, &error.to_string()))?;
        let peer = client.peer().clone();
        editors.insert(session.process_id, client);
        Ok(peer)
    }

    /// After a transport failure: the editor may be gone, so the next call
    /// connects afresh and chooses again.
    async fn forget(&self, session: &SessionRecord) {
        self.editors.lock().await.remove(&session.process_id);
        let mut selected = lock(&self.selected);
        if selected
            .as_ref()
            .is_some_and(|chosen| chosen.process_id == session.process_id)
        {
            *selected = None;
        }
    }

    fn instances_list(&self) -> CallToolResult {
        match running_sessions() {
            Ok(sessions) => text_result(describe_instances(&sessions)),
            Err(reason) => error_result(reason),
        }
    }

    fn instances_select(&self, request: &CallToolRequestParams) -> CallToolResult {
        let port = request
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.get("port"))
            .and_then(|port| port.as_u64());
        let sessions = match running_sessions() {
            Ok(sessions) => sessions,
            Err(reason) => return error_result(reason),
        };
        let Some(session) = sessions
            .iter()
            .find(|session| Some(u64::from(session.port)) == port)
        else {
            return error_result(format!(
                "No running editor on that port.\n{}",
                describe_instances(&sessions)
            ));
        };
        *lock(&self.selected) = Some(session.clone());
        // With several editors, none had its tools listed until now.
        let _ = self.tools_changed.send(());
        text_result(format!("Selected the editor on port {}.", session.port))
    }

    /// For a client that cannot poll a task: polls it here, and answers with
    /// its result once it is done. Cancelling the call cancels the task.
    async fn wait_for_task(
        &self,
        editor: &Peer<RoleClient>,
        created: CreateTaskResult,
        context: &RequestContext<RoleServer>,
    ) -> CallToolResult {
        let task_id = created.task.task_id;
        let poll_interval = Duration::from_millis(created.task.poll_interval_ms.unwrap_or(1000));
        loop {
            tokio::select! {
                () = tokio::time::sleep(poll_interval) => {}
                () = context.ct.cancelled() => {
                    let _ = editor.cancel_task(CancelTaskParams::new(task_id)).await;
                    return error_result("cancelled".to_owned());
                }
            }
            let task = match editor.get_task(GetTaskParams::new(task_id.clone())).await {
                Ok(answer) => answer.task,
                Err(error) => return error_result(error.to_string()),
            };
            match task.payload {
                TaskPayload::Working | TaskPayload::InputRequired { .. } => {}
                TaskPayload::Completed { result } => {
                    return serde_json::from_value(serde_json::Value::Object(result))
                        .unwrap_or_else(|error| error_result(error.to_string()));
                }
                TaskPayload::Failed { error } => {
                    return error_result(serde_json::Value::Object(error).to_string());
                }
                TaskPayload::Cancelled => return error_result("cancelled".to_owned()),
                other => {
                    return error_result(format!(
                        "the editor's task is in a state this shim does not know: {other:?}"
                    ));
                }
            }
        }
    }
}

impl ServerHandler for Shim {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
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
        let mut tools = own_tools();
        // Without a chosen editor the client sees only the shim's tools, and
        // hears when the editor's arrive.
        if let Ok((session, editor)) = self.chosen_editor().await {
            match editor.list_all_tools().await {
                Ok(editor_tools) => tools.extend(editor_tools),
                Err(_) => self.forget(&session).await,
            }
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        match request.name.as_ref() {
            "instances.list" => return Ok(self.instances_list().into()),
            "instances.select" => return Ok(self.instances_select(&request).into()),
            _ => {}
        }
        let (session, editor) = match self.chosen_editor().await {
            Ok(chosen) => chosen,
            Err(reason) => return Ok(error_result(reason).into()),
        };
        let forwarded = tokio::select! {
            forwarded = editor.call_tool_once(request) => forwarded,
            () = context.ct.cancelled() => return Ok(error_result("cancelled".to_owned()).into()),
        };
        match forwarded {
            Ok(CallToolResponse::Task(created)) => {
                let client_supports_tasks = context
                    .client_capabilities()
                    .is_some_and(|capabilities| capabilities.supports_tasks());
                if client_supports_tasks {
                    lock(&self.task_editors)
                        .insert(created.task.task_id.clone(), session.process_id);
                    Ok(CallToolResponse::Task(created))
                } else {
                    Ok(self.wait_for_task(&editor, created, &context).await.into())
                }
            }
            Ok(response) => Ok(response),
            Err(error) => {
                self.forget(&session).await;
                Ok(error_result(did_not_answer(session.port, &error.to_string())).into())
            }
        }
    }

    async fn get_task(
        &self,
        request: GetTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetTaskResult, ErrorData> {
        let editor = self.editor_of_task(&request.task_id).await?;
        editor
            .get_task(request)
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    async fn cancel_task(
        &self,
        request: CancelTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        let editor = self.editor_of_task(&request.task_id).await?;
        editor
            .cancel_task(request)
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(requested.supported_by(&self.get_info().capabilities))
    }

    /// A 2026-07-28 client hears of tool changes here; one on the
    /// `initialize` handshake through `watch_editors`.
    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let mut tools_changed = self.tools_changed.subscribe();
        loop {
            tokio::select! {
                changed = tools_changed.recv() => {
                    if matches!(changed, Err(broadcast::error::RecvError::Closed)) {
                        return Ok(());
                    }
                    // A client that did not ask for these gets none.
                    let _ = context.sink().notify_tool_list_changed().await;
                }
                () = context.cancelled() => return Ok(()),
            }
        }
    }
}

impl Shim {
    async fn editor_of_task(&self, task_id: &str) -> Result<Peer<RoleClient>, ErrorData> {
        let process_id = lock(&self.task_editors).get(task_id).copied();
        let Some(process_id) = process_id else {
            return Err(ErrorData::invalid_params(
                format!("no task `{task_id}` was started through this connection"),
                None,
            ));
        };
        self.editor_of_process(process_id)
            .await
            .map_err(|reason| ErrorData::invalid_params(reason, None))
    }
}

fn did_not_answer(port: u16, error: &str) -> String {
    format!(
        "The Coollab editor on port {port} did not answer ({error}). It may have closed - start it again, then `instances.list`."
    )
}

fn own_tools() -> Vec<Tool> {
    let object = |value: serde_json::Value| match value {
        serde_json::Value::Object(object) => object,
        _ => Map::new(),
    };
    vec![
        Tool::new(
            "instances.list",
            "The running Coollab editors: port, project, launch time and build. Pick one with instances.select when several are running.",
            object(json!({ "type": "object", "properties": {} })),
        ),
        Tool::new(
            "instances.select",
            "Which running Coollab editor the other tools talk to, by port.",
            object(json!({
                "type": "object",
                "properties": { "port": { "type": "integer" } },
                "required": ["port"],
            })),
        ),
    ]
}

fn text_result(text: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn error_result(text: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text)])
}

/// A poisoned lock only means another call panicked mid-update; the maps and
/// the selection stay usable.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
