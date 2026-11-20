use super::available_node;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, NodeId, UiNodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::ValueMetadata;
use utils::{OptionExt, Result, internal_error};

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
    #[schemars(with = "serde_json::Value")]
    pub editing_spec: ValueMetadata,
}

impl Command for SetEditingSpec {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mut kind = ctx
            .document
            .node(self.node)
            .with_internal_context(|| format!("setting the editing spec of node {}", self.node))?
            .payload
            .kind()
            .clone();
        match &mut kind {
            UiNodeKind::Value(value) => value.editing_spec = self.editing_spec,
            UiNodeKind::Input(input) => input.editing_spec = Some(self.editing_spec),
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => {
                return Err(internal_error!(
                    "setting the editing spec of node {}, which has none",
                    self.node
                ));
            }
        }
        ctx.apply(Edit::SetKind {
            id: self.node,
            kind,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let (id, kind) = match available_node(ctx, Some(self.node)) {
            Ok(node) => node,
            Err(unavailable) => return unavailable,
        };
        match kind.editing_spec() {
            Some(spec) if spec.variant_name() == self.editing_spec.variant_name() => {
                Availability::Available
            }
            Some(spec) => Availability::Unavailable {
                reason: format!(
                    "node {id} holds a {}, not a {}",
                    spec.variant_name(),
                    self.editing_spec.variant_name()
                ),
            },
            None => Availability::Unavailable {
                reason: format!(
                    "node {id} holds no value: only a Value node, or an Input node of a value, does"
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
