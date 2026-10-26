use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, NodeId, input_id};
use runtime::operations::prelude::DataType;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;
use values::prelude::Value;

/// Set the value of one of a node's value pins - what a slider in the node's
/// body will send. Consecutive values on the same pin merge into one undo
/// entry, which `EndEntry` with the same key closes.
#[derive(Deserialize, JsonSchema)]
pub struct SetPinValue {
    pub node: NodeId,
    /// The pin's `NAME`, as the shader declares it.
    pub pin: String,
    /// `{"Float": 0.5}`, `{"Int": 2}`, `{"Vec2": [0.1, 0.2]}`... `null`
    /// puts the pin back to its default.
    pub value: Option<Value>,
}

impl SetPinValue {
    pub fn coalesce_key(&self) -> CoalesceKey {
        CoalesceKey::PinValue {
            node: self.node,
            pin: self.pin.clone(),
        }
    }
}

impl Command for SetPinValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetPinValue {
            id: self.node,
            input: input_id(&self.pin),
            value: self.value,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.graph().node(self.node) else {
            return super::require_nodes(ctx, [&self.node]);
        };
        let Some(pin) = node.payload.input_pin(input_id(&self.pin)) else {
            return Availability::Unavailable {
                reason: format!("node {} has no pin named \"{}\"", self.node, self.pin),
            };
        };
        if pin.metadata().is_none() {
            return Availability::Unavailable {
                reason: format!(
                    "pin \"{}\" takes a {:?}, which only a wire can provide",
                    self.pin,
                    pin.data_type()
                ),
            };
        }
        match &self.value {
            Some(value) if DataType::of_value(value) != pin.data_type() => {
                Availability::Unavailable {
                    reason: format!(
                        "pin \"{}\" takes a {:?}, not a {:?}",
                        self.pin,
                        pin.data_type(),
                        DataType::of_value(value)
                    ),
                }
            }
            _ => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        format!("Set {}", self.pin)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.coalesce_key(),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetPinValue {
    const RISK: Risk = Risk::Undoable;
}
