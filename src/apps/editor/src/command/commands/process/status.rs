use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::whos_here::live_persons;
use editor_session::BuildIdentity;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Which process this is: the executable, its git commit and build time, when
/// it was launched, the port it serves and where it logs. The first thing a driver should
/// check, so it never spends an hour talking to a stale build.
#[derive(Deserialize, JsonSchema)]
pub struct Status;

impl Command for Status {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(json!({
            "person": ctx.settings.person(),
            "others_here": ctx.projects.current.as_ref().map(|project| {
                live_persons(project.session(), ctx.document)
                    .into_iter()
                    .map(|(person, seen_seconds_ago)| json!({ "person": person, "seen_seconds_ago": seen_seconds_ago }))
                    .collect::<Vec<_>>()
            }),
            "build": build_identity(ctx.server.and_then(|server| server.executable_built_at_unix_seconds)),
            "server": ctx.server.map(|server| json!({
                "port": server.port,
                "launched_at_unix_seconds": server.launched_at_unix_seconds,
            })),
            "log_file": ctx.log.map(|log| log.file.display().to_string()),
            "unanswered_crash": ctx.log.and_then(|log| log.unanswered_crash.as_ref()).map(|log| log.display().to_string()),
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

impl StaticRisk for Status {
    const RISK: Risk = Risk::ReadOnly;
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
