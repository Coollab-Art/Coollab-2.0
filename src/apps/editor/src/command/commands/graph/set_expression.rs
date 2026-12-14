use super::{available_node, edit_kind};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, UiNodeKind};
use coollab_formats::ExpressionDeclaration;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::ValueType;
use utils::{Result, internal_error};

/// Set the code of a Math Expression UiNode, a WGSL expression reading each of its inputs by its
/// name (`a * sin(b)`), and the type of what it returns (`"Number"`, `"Position2D"`): its inputs
/// become the names the code reads, each a Number, the wires and the values set on those it
/// still reads kept.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetExpression {
    pub node: NodeId,
    pub code: String,
    #[schemars(with = "String")]
    pub returns: ValueType,
}

impl Command for SetExpression {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let node = self.node;
        edit_kind(ctx, node, "setting the expression", |kind| {
            let UiNodeKind::Expression(expression) = kind else {
                return Err(internal_error!(
                    "setting the expression of node {node}, which is no Math Expression"
                ));
            };
            *expression = ExpressionDeclaration {
                code: self.code,
                returns: self.returns,
            };
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let (id, kind) = match available_node(ctx, Some(self.node)) {
            Ok(node) => node,
            Err(unavailable) => return unavailable,
        };
        if !matches!(kind, UiNodeKind::Expression(_)) {
            return Availability::unavailable(format!("node {id} is no Math Expression"));
        }
        if !ExpressionDeclaration::returnable_types().any(|returnable| returnable == self.returns) {
            return Availability::unavailable(format!(
                "a Math Expression returns a number or a vector, not a {}",
                self.returns.label()
            ));
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Set the expression to {}", self.code)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetExpression {
    const RISK: Risk = Risk::Undoable;
}
