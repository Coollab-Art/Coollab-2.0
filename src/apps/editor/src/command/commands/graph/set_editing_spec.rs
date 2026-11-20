use super::{available_editing_spec, edit_kind};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{NodeId, UiNodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::ValueMetadata;
use utils::{Result, internal_error};

/// Set how the value of a Value node, or the default of an Input node, is
/// edited - its range, its step - the value or default included. Of the
/// same type as the one it replaces. Consecutive specs on the same node
/// merge into one undo entry, which `EndEntry` with the same key closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetEditingSpec {
    pub node: NodeId,
    /// `{"Number": {"default": 0.5, "identity": null, "min": 0, "max": 1,
    /// "steps": null}}`: as `document.dump` shows a node's.
    pub editing_spec: ValueMetadata,
}

impl Command for SetEditingSpec {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (node, editing_spec) = (self.node, self.editing_spec);
        edit_kind(ctx, node, "setting the editing spec", |kind| {
            match kind {
                UiNodeKind::Value(value) => value.editing_spec = editing_spec,
                UiNodeKind::Input(input) => input.editing_spec = Some(editing_spec),
                UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => {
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
        let (id, spec) = match available_editing_spec(ctx, self.node) {
            Ok(node) => node,
            Err(unavailable) => return unavailable,
        };
        match spec.variant_name() == self.editing_spec.variant_name() {
            true => Availability::Available,
            false => Availability::Unavailable {
                reason: format!(
                    "node {id} holds a {}, not a {}",
                    spec.variant_name(),
                    self.editing_spec.variant_name()
                ),
            },
        }
    }

    fn display_name(&self) -> String {
        "Set editing spec".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::NodeValue(self.node),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetEditingSpec {
    const RISK: Risk = Risk::Undoable;
}
