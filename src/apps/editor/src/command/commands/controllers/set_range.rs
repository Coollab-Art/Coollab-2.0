use super::{continuous_of, found_continuous, require_action_suits, set_action};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::MappingId;
use control::{Action, MappedRange};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set the values a controller mapping's continuous control spans, its own:
/// editing the input's range never moves it. Consecutive ranges of one mapping
/// merge into one undo entry, which `history.end_entry` closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRange {
    pub mapping: MappingId,
    /// `{"Numbers": {"range": {"min": 0, "max": 10}, "step": null, "scale": "Linear"}}` for a
    /// number or an integer, its scale `Linear` or `Logarithmic` (a range of one sign, neither
    /// end at 0); `{"Options": [...]}` for an Enum, in the order the
    /// control's travel steps through them; `"Bool"` for a Bool.
    pub range: MappedRange,
}

impl Command for SetRange {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (_, takeover) = found_continuous(ctx, self.mapping)?;
        set_action(
            ctx,
            self.mapping,
            Action::Continuous {
                range: self.range,
                takeover,
            },
        )?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match continuous_of(ctx, self.mapping) {
            Err(unavailable) => unavailable,
            Ok((_, takeover)) => {
                let action = Action::Continuous {
                    range: self.range.clone(),
                    takeover,
                };
                require_action_suits(ctx, self.mapping, &action)
            }
        }
    }

    fn display_name(&self) -> String {
        "Set the control's range".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::ControllerMapping(self.mapping),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetRange {
    const RISK: Risk = Risk::Undoable;
}
