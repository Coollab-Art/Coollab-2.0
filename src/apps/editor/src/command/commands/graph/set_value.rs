use super::{available_editing_spec, edit_kind};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{NodeId, UiNodeKind, spec_with_default};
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
        edit_kind(ctx, self.node, "setting the value", |kind| match kind {
            UiNodeKind::Value(value) => {
                value.editing_spec = spec_with_default(&value.editing_spec, &self.value)?;
                Ok(())
            }
            UiNodeKind::Input(input) => {
                let spec = input
                    .editing_spec
                    .as_ref()
                    .internal_context("setting the default of an input that has none")?;
                input.editing_spec = Some(spec_with_default(spec, &self.value)?);
                Ok(())
            }
            UiNodeKind::Scene(_) | UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => Err(
                internal_error!("setting the value of node {}, which holds none", self.node),
            ),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let spec = match available_editing_spec(ctx, self.node) {
            Ok((_, spec)) => spec,
            Err(unavailable) => return unavailable,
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
