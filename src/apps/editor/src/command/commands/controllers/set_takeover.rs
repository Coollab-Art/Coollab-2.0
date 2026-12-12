use super::{action_of, require_mapping, set_action};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::MappingId;
use control::{Action, Takeover};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Set what a controller mapping's continuous control does when its position
/// and the value disagree, after the value was set otherwise (a mouse edit,
/// another control): `Pickup` waits until the control passes the value,
/// `Jump` goes to the control at once, `ValueScaling` follows its moves so
/// both meet at the end of its travel.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTakeover {
    pub mapping: MappingId,
    pub takeover: Takeover,
}

impl Command for SetTakeover {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let Action::Continuous { range, .. } = action_of(ctx, self.mapping)?.clone() else {
            return Err(internal_error!(
                "setting the takeover of a button action, which availability refuses"
            ));
        };
        set_action(
            ctx,
            self.mapping,
            Action::Continuous {
                range,
                takeover: self.takeover,
            },
        )?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match action_of(ctx, self.mapping) {
            Err(_) => require_mapping(ctx, self.mapping),
            Ok(Action::Button(_)) => Availability::unavailable(
                "this mapping acts on presses, which never disagree with the value",
            ),
            Ok(Action::Continuous { takeover, .. }) if *takeover == self.takeover => {
                Availability::nothing_to_do("the mapping already takes over so")
            }
            Ok(Action::Continuous { .. }) => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Set the control's takeover".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetTakeover {
    const RISK: Risk = Risk::Undoable;
}
