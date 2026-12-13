use super::{found_mapping, require_mapping};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, MappingId};
use control::{Reading, ReadingMode, SetBy};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick how a controller mapping reads its control's MIDI control changes: `Absolute` for a knob
/// or a fader, `{"Relative": "TwosComplement" | "BinaryOffset" | "SignMagnitude"}` for an endless
/// encoder, in its firmware's convention. What the control sends then revises it no more.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetReading {
    pub mapping: MappingId,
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
        let mut mapping = found_mapping(ctx, self.mapping)?;
        mapping.mapping.reading = self.reading();
        ctx.apply(Edit::SetControllerMapping {
            id: self.mapping,
            mapping,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.document.controller_mapping(self.mapping) {
            None => require_mapping(ctx, self.mapping),
            Some(mapping) if mapping.mapping.reading == self.reading() => {
                Availability::nothing_to_do("the mapping already reads its control this way")
            }
            Some(_) => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Set how the control is read".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetReading {
    const RISK: Risk = Risk::Undoable;
}
