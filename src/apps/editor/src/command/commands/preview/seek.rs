use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move the preview's time to `time_in_nanoseconds`, its state kept: what its particles and
/// trails hold stays. This user's, never the project's: nothing to undo.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Seek {
    pub time_in_nanoseconds: i64,
    pub by: SeekBy,
}

/// How the time gets there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeekBy {
    /// Step by step, as the time field is dragged: forward, the preview steps by the change, as
    /// if time flew, playing or paused; backward, a jump.
    Stepping,
    /// At once, as a time typed: the preview's next step is told time jumped (`time_jump`) and
    /// moves by nothing; paused, the frames after it hold.
    Jump,
}

impl Command for Seek {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let clock = ctx.preview.clock_mut();
        match self.by {
            SeekBy::Stepping => clock.step_to(self.time_in_nanoseconds),
            SeekBy::Jump => clock.jump_to(self.time_in_nanoseconds),
        }
        ctx.projects.view_changed()?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Move the preview's time".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Seek {
    const RISK: Risk = Risk::NonDestructive;
}
