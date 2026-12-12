use super::{action_of, require_action_suits, set_action};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext,
    CommandOutput, Risk, StaticRisk,
};
use crate::document::MappingId;
use control::{Action, MappedRange, Takeover};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Set the values a controller mapping's continuous control spans, its own:
/// editing the input's range never moves it. Consecutive ranges of one mapping
/// merge into one undo entry, which `history.end_entry` closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRange {
    pub mapping: MappingId,
    /// `{"Numbers": {"range": {"min": 0, "max": 10}, "step": null}}` for a
    /// number or an integer; `{"Options": [...]}` for an Enum, in the order the
    /// control's travel steps through them; `"Bool"` for a Bool.
    pub range: MappedRange,
}

impl SetRange {
    fn takeover(&self, ctx: &CommandContext) -> Option<Takeover> {
        match action_of(ctx, self.mapping).ok()? {
            Action::Continuous { takeover, .. } => Some(*takeover),
            Action::Button(_) => None,
        }
    }
}

impl Command for SetRange {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let takeover = (self.takeover(ctx)).ok_or_else(|| {
            internal_error!("setting the range of a button action, which availability refuses")
        })?;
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
        let Some(takeover) = self.takeover(ctx) else {
            if ctx.document.controller_mapping(self.mapping).is_none() {
                return super::require_mapping(ctx, self.mapping);
            }
            return Availability::unavailable(
                "this mapping acts on presses, with no range: give it a continuous action with `controllers.set_action`",
            );
        };
        let action = Action::Continuous {
            range: self.range.clone(),
            takeover,
        };
        require_action_suits(ctx, self.mapping, &action)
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
