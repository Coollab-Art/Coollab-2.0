use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput};
use editor_session::BuildIdentity;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Which build this editor is, how it can be reached, and whatever error it is
/// currently showing: the executable, its git commit and build time, the port
/// it serves, and the last failure. The first thing a driver should check, so
/// it never spends an hour talking to a stale build - or wondering why the
/// preview is blank.
#[derive(Deserialize, JsonSchema)]
pub struct Status;

impl Command for Status {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        Ok(CommandOutput::Json(json!({
            "build": build_identity(ctx.server.and_then(|server| server.executable_built_at_unix_seconds)),
            "server": ctx.server.map(|server| json!({
                "port": server.port,
                "launched_at_unix_seconds": server.launched_at_unix_seconds,
            })),
            "last_error": ctx.last_error.as_ref().map(|error| json!({
                "message": error.message,
                "is_internal": error.is_internal,
            })),
        })))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Show build and server status".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// What tells one build of the editor from another. Also what the session
/// file records, so a client can pick an instance before connecting.
/// `built_at_unix_seconds` is passed in rather than read here: it comes from
/// the executable's own modification time, and touching the filesystem is what
/// `command/` may not do (`guidelines/editor.md`).
pub fn build_identity(built_at_unix_seconds: Option<u64>) -> BuildIdentity {
    BuildIdentity {
        executable: std::env::current_exe()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        git_commit: env!("COOLLAB_GIT_COMMIT").to_owned(),
        built_at_unix_seconds,
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}
