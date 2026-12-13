use super::{found_mapping, require_mapping};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, MappingId};
use control::{Reading, SetBy};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set how a controller mapping reads its control's MIDI control changes: `Absolute` for a knob
/// or a fader, `{"Relative": "TwosComplement" | "BinaryOffset" | "SignMagnitude"}` for an endless
/// encoder, in its firmware's convention. `set_by` says who decided:
/// `{"Detected": {"settled": false}}` is the app reading the control's messages, which goes on
/// revising it and is never an undo entry; `"Chosen"` is the user's pick, undoable and never
/// revised again.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetReading {
    pub mapping: MappingId,
    pub reading: Reading,
}

impl Command for SetReading {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mut mapping = found_mapping(ctx, self.mapping)?;
        mapping.mapping.reading = self.reading;
        let edit = Edit::SetControllerMapping {
            id: self.mapping,
            mapping,
        };
        match self.reading.set_by {
            // The app learning, not the user doing: undoing an edit must not walk back through it.
            SetBy::Detected { .. } => ctx.document.apply_unrecorded(vec![edit])?,
            SetBy::Chosen => ctx.apply(edit)?,
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.document.controller_mapping(self.mapping) {
            None => require_mapping(ctx, self.mapping),
            Some(mapping) if mapping.mapping.reading == self.reading => {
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

/// A detected reading changes nothing undo records, a chosen one is undoable.
impl StaticRisk for SetReading {
    const RISK: Risk = Risk::NonDestructive;
}
