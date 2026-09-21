use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Which build this editor is, and how it can be reached: the executable,
/// its git commit and build time, and the port it serves. The first thing a
/// driver should check, so it never spends an hour talking to a stale build.
#[derive(Deserialize, JsonSchema)]
pub struct Status;

impl Command for Status {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        Ok(CommandOutput::Json(json!({
            "build": build_identity(),
            "server": ctx.server.map(|server| json!({
                "port": server.port,
                "launched_at_unix_seconds": server.launched_at_unix_seconds,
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
pub fn build_identity() -> serde_json::Value {
    json!({
        "executable": std::env::current_exe().map(|path| path.display().to_string()).unwrap_or_default(),
        "git_commit": env!("COOLLAB_GIT_COMMIT"),
        "built_at_unix_seconds": env!("COOLLAB_BUILD_TIMESTAMP").parse::<u64>().unwrap_or(0),
        "version": env!("CARGO_PKG_VERSION"),
    })
}
