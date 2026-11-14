use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result, ResultExt};

/// What the GPU, the cache store and the process hold, as last sampled (once
/// a second): wgpu's live objects and their bytes, the driver's allocated and
/// reserved memory, the store's entries by kind of output, its free textures
/// and buffers, and the process's resident memory. What the `gpu.resources`
/// window shows now.
#[derive(Deserialize, JsonSchema)]
pub struct ReadResources;

impl Command for ReadResources {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let sample = ctx
            .resources
            .latest()
            .context("no sample yet: the first is taken in the editor's first frame")?;
        let json = serde_json::to_value(sample)
            .internal_context("a resource sample does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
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
