use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::Edit;
use runtime::PlaybackSpeed;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set how fast the preview plays: how many seconds of the scene's time a second of real time
/// is. Strictly positive - pause it to stop time. The project's, undone and shared with the
/// people working on it; consecutive speeds merge into one undo entry, which `history.end_entry`
/// closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSpeed {
    pub speed: f64,
}

impl Command for SetSpeed {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetPlaybackSpeed(PlaybackSpeed::new(self.speed)?))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        speed_availability(ctx, self.speed)
    }

    fn display_name(&self) -> String {
        "Set the preview's speed".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::PlaybackSpeed,
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetSpeed {
    const RISK: Risk = Risk::Undoable;
}

/// Whether the preview's speed can be set to `speed`: [`SetSpeed`]'s availability, which a
/// controller driving it shares.
pub(crate) fn speed_availability(ctx: &CommandContext, speed: f64) -> Availability {
    if ctx.document.playback_speed().get() == speed {
        return Availability::nothing_to_do("the preview plays at this speed already");
    }
    Availability::Available
}
