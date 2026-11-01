use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use utils::Result;

/// Measure how a sync client (Drive, Dropbox) carries a folder between
/// sessions: one probe per folder writes records, a heartbeat and markers
/// into its own subfolder and reports how and when the others' arrive, in
/// `<folder>/<session>/report.json`. Give two local copies of one shared
/// folder - two accounts of one sync client - to measure the round trip
/// through its servers. Answers the probes' task ids.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeSync {
    pub folders: Vec<PathBuf>,
    /// How long the probes run.
    #[serde(default = "default_minutes")]
    pub minutes: f32,
}

fn default_minutes() -> f32 {
    30.0
}

impl Command for ProbeSync {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mut tasks = Vec::new();
        for folder in self.folders {
            let handle = ctx.tasks.spawn(crate::project::ProbeSync {
                folder,
                minutes: self.minutes,
            })?;
            // `WhenUnwanted::Continue`: dropping the handle leaves it running.
            tasks.push(handle.id().0);
        }
        Ok(CommandOutput::Json(json!({ "tasks": tasks })).into())
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::desktop_only!("Probing a synced folder"))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        match self.folders.iter().find(|folder| !folder.is_dir()) {
            Some(missing) => Availability::Unavailable {
                reason: format!("'{}' is not a folder", missing.display()),
            },
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        format!("Probe the sync of {} folders", self.folders.len())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Writes only into folders of its own.
impl StaticRisk for ProbeSync {
    const RISK: Risk = Risk::NonDestructive;
}
