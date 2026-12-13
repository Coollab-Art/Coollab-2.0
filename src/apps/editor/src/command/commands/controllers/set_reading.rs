use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Edit;
use control::{Control, ControlKind, Reading, ReadingMode, SetBy};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick how a MIDI control change is read, for every mapping of it: `Absolute` for a knob or a
/// fader, `{"Relative": "TwosComplement" | "BinaryOffset" | "SignMagnitude"}` for an endless
/// encoder, in its firmware's convention. What the control sends then revises it no more.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetReading {
    /// `{"device": "nanoKONTROL2", "channel": 0, "kind": {"ControlChange": 14}}`.
    pub control: Control,
    pub mode: ReadingMode,
}

impl SetReading {
    fn reading(&self) -> Reading {
        Reading {
            mode: self.mode,
            set_by: SetBy::Chosen,
        }
    }
}

impl Command for SetReading {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let reading = self.reading();
        ctx.apply(Edit::SetControlReading {
            control: self.control,
            reading,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let ControlKind::ControlChange(_) = self.control.kind else {
            return Availability::unavailable(format!(
                "{} sends no control change: only a MIDI control change can be an encoder's steps",
                self.control
            ));
        };
        if ctx.document.control_reading(&self.control) == Some(self.reading()) {
            return Availability::nothing_to_do("the control is already read this way");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Set how {} is read", self.control)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetReading {
    const RISK: Risk = Risk::Undoable;
}
