use super::{available_editing_spec, edit_kind};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{AuthoredId, UiNodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::EditingSpec;
use utils::{Result, internal_error};

/// Set how the value of a Value UiNode, or the default of an Input UiNode -
/// and the values the UiNodes placing its scene set on that input - is
/// edited: its soft range, its scale and drag speed, its step, its
/// precision. Not the value itself
/// (`graph.set_slot_value` on its input `own_value`). Consecutive specs on the
/// same UiNode merge into one undo entry, which `EndEntry` with the same key
/// closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetEditingSpec {
    pub node: AuthoredId,
    /// `{"soft_range": {"min": 0, "max": null}, "drag_speed": 0.5, "step": 0.1}`
    /// (`null` an infinite end), or on a log scale `{"scale": "log",
    /// "drag_log_speed": 0.2}` (decades per cm); any part left out: as
    /// `document.dump` shows a UiNode's.
    pub editing_spec: EditingSpec,
}

impl Command for SetEditingSpec {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (node, editing_spec) = (self.node, self.editing_spec);
        edit_kind(ctx, node, "setting the editing spec", |kind| {
            match kind {
                UiNodeKind::Value(value) => value.editing_spec = editing_spec,
                UiNodeKind::Input(input) => input.editing_spec = editing_spec,
                UiNodeKind::Scene(_)
                | UiNodeKind::InheritedInput(_)
                | UiNodeKind::Output(_)
                | UiNodeKind::Rule(_)
                | UiNodeKind::TableOfParticles(_)
                | UiNodeKind::Expression(_)
                | UiNodeKind::AudioLevels(_) => {
                    return Err(internal_error!(
                        "setting the editing spec of node {node}, which has none"
                    ));
                }
            }
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match available_editing_spec(ctx, self.node) {
            Ok(_) => Availability::Available,
            Err(unavailable) => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Set editing spec".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::EditingSpec(self.node),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetEditingSpec {
    const RISK: Risk = Risk::Undoable;
}
