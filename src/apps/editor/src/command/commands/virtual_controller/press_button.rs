use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use control::BUTTON_COUNT;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Press one of the virtual controller's buttons, or release it, as a pad of a
/// MIDI controller: what it is mapped onto follows at the next frame.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PressButton {
    /// Which button, from 0 to 7: the virtual controller shows them numbered 1 to 8.
    pub button: usize,
    /// `false` releases it.
    pub pressed: bool,
}

impl Command for PressButton {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        (ctx.controllers.devices_mut().virtual_controller_mut())
            .set_pressed(self.button, self.pressed);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.button >= BUTTON_COUNT {
            return Availability::unavailable(format!(
                "the virtual controller has buttons 0 to {}",
                BUTTON_COUNT - 1
            ));
        }
        let virtual_controller = ctx.controllers.devices().virtual_controller();
        if virtual_controller.is_pressed(self.button) == self.pressed {
            return Availability::nothing_to_do(if self.pressed {
                "the button is already pressed"
            } else {
                "the button is not pressed"
            });
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        let verb = if self.pressed { "Press" } else { "Release" };
        format!("{verb} virtual button {}", self.button + 1)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It moves the virtual controller, which undo does not record; what that drives it does.
impl StaticRisk for PressButton {
    const RISK: Risk = Risk::NonDestructive;
}
