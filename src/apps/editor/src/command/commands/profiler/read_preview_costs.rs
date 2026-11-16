use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// What the preview costs: each node's times over the last frames counted,
/// its scene's ops summed in, and each op of its last frame with its recent
/// CPU and GPU times - or that nothing ran in it, the preview unchanged.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadPreviewCosts;

impl Command for ReadPreviewCosts {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(ctx.preview_profile.costs_json(ctx.document)).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Read what each node and op of the preview costs".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadPreviewCosts {
    const RISK: Risk = Risk::ReadOnly;
}
