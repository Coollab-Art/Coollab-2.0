use super::available_node;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, NodeId, UiNodeKind, spec_with_default};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::prelude::Value;
use utils::{OptionExt, Result, internal_error};

/// Set what a Value node gives - which recompiles nothing - or what an
/// Input node gives where nothing is wired into its scene's input: its
/// default. Consecutive values on the same node merge into one undo entry, which
/// `EndEntry` with the same key closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetValue {
    pub node: NodeId,
    /// `{"Number": 0.5}`, `{"Bool": true}`, `{"Text": "hello"}`...
    pub value: Value,
}

impl Command for SetValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let kind = ctx
            .document
            .node(self.node)
            .with_internal_context(|| format!("setting the value of node {}", self.node))?
            .payload
            .kind()
            .clone();
        let kind = match kind {
            UiNodeKind::Value(mut value) => {
                value.editing_spec = spec_with_default(&value.editing_spec, &self.value)?;
                UiNodeKind::Value(value)
            }
            UiNodeKind::Input(mut input) => {
                let spec = input
                    .editing_spec
                    .as_ref()
                    .internal_context("setting the default of an input that has none")?;
                input.editing_spec = Some(spec_with_default(spec, &self.value)?);
                UiNodeKind::Input(input)
            }
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => {
                return Err(internal_error!(
                    "setting the value of node {}, which holds none",
                    self.node
                ));
            }
        };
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
        let Some(spec) = kind.editing_spec() else {
            return Availability::Unavailable {
                reason: format!(
                    "node {id} holds no value: only a Value node, or an Input node of a value, does"
                ),
            };
        };
        match spec_with_default(spec, &self.value) {
            Ok(_) => Availability::Available,
            Err(error) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        "Set value".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::NodeValue(self.node),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetValue {
    const RISK: Risk = Risk::Undoable;
}
