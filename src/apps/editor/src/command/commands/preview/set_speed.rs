use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use runtime::PlaybackSpeed;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set how fast the preview plays: how many seconds of the scene's time a second of real time
/// is. Strictly positive - pause it to stop time. This user's, never the project's: nothing to
/// undo.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSpeed {
    pub speed: f64,
}

impl Command for SetSpeed {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let speed = PlaybackSpeed::new(self.speed)?;
        ctx.preview.clock_mut().set_speed(speed);
        ctx.projects.view_changed()?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Set the preview's speed".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetSpeed {
    const RISK: Risk = Risk::NonDestructive;
}
