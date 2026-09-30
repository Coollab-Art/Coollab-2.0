use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use editor_session::BuildIdentity;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Which process this is: the executable, its git commit and build time, when
/// it was launched and the port it serves. The first thing a driver should
/// check, so it never spends an hour talking to a stale build.
#[derive(Deserialize, JsonSchema)]
pub struct Status;

impl Command for Status {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(json!({
            "build": build_identity(ctx.server.and_then(|server| server.executable_built_at_unix_seconds)),
            "server": ctx.server.map(|server| json!({
                "port": server.port,
                "launched_at_unix_seconds": server.launched_at_unix_seconds,
            })),
        })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Show which build is running".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Status {
    const MUTATES: Mutates = Mutates::Nothing;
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
