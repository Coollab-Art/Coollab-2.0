use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result, ResultExt};

/// What the GPU, the cache store and the process hold, as last sampled (once
/// a second): wgpu's live objects and their bytes, the store's entries by
/// kind of output, the process's resident memory, etc.
#[derive(Deserialize, JsonSchema)]
pub struct ReadResources;

impl Command for ReadResources {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let sample = ctx
            .resource_monitor
            .latest()
            .internal_context("no sample yet, which the command's availability refuses")?;
        let json = serde_json::to_value(sample)
            .internal_context("a resource sample does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.resource_monitor.latest() {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "no sample yet: the first is taken in the editor's first frame".to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        "Read what the GPU, the cache and the process hold".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadResources {
    const RISK: Risk = Risk::ReadOnly;
}
