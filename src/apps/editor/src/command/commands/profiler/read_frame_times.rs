use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt};

/// What the editor's frames took on the UI thread over the last seconds, in
/// milliseconds: the interval between frames, each phase, the task slices by
/// kind, and the frames whose work stood out.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadFrameTimes;

impl Command for ReadFrameTimes {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let json = serde_json::to_value(ctx.frame_times.summary(web_time::Instant::now()))
            .internal_context("a frame times summary does not serialize")?;
        Ok(CommandOutput::Json(json).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Read what the editor's frames take".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadFrameTimes {
    const RISK: Risk = Risk::ReadOnly;
}
