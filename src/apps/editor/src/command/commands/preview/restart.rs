use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    RecompileRequest, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Start the preview over: compile it again, its feedback trails, its other
/// states and its time back to their start. An edit of the graph keeps them.
#[derive(Deserialize, JsonSchema)]
pub struct Restart;

impl Command for Restart {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.recompile_requested = Some(RecompileRequest::Restarting);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Restart the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// What it loses comes back by itself: a trail is drawn again.
impl StaticRisk for Restart {
    const RISK: Risk = Risk::NonDestructive;
}
