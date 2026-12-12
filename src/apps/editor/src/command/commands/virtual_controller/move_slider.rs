use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use control::SLIDER_COUNT;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move one of the virtual controller's sliders, as a fader of a MIDI
/// controller: what it is mapped onto follows at the next frame.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveSlider {
    /// Which slider, from 0 to 7: the virtual controller shows them numbered 1 to 8.
    pub slider: usize,
    /// From 0 to 1.
    pub position: f64,
}

impl Command for MoveSlider {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        (ctx.controllers.devices_mut().virtual_controller_mut())
            .move_slider(self.slider, self.position);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        if self.slider >= SLIDER_COUNT {
            return Availability::unavailable(format!(
                "the virtual controller has sliders 0 to {}",
                SLIDER_COUNT - 1
            ));
        }
        if !(0.0..=1.0).contains(&self.position) {
            return Availability::unavailable("a slider's position is from 0 to 1");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Move virtual slider {}", self.slider + 1)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It moves the virtual controller, which undo does not record; what that drives it does.
impl StaticRisk for MoveSlider {
    const RISK: Risk = Risk::NonDestructive;
}
