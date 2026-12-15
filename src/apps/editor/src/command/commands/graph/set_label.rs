use super::{available_node, edit_kind};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, UiNodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Rename an Input, Output or Value node: what its scene's input or output
/// is called on the nodes placing the scene. Their wires and values stay:
/// they name it by its id, which is kept.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLabel {
    pub node: AuthoredId,
    pub label: String,
}

impl Command for SetLabel {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_kind(ctx, self.node, "renaming", |kind| {
            let label = match kind {
                UiNodeKind::Input(input) => &mut input.label,
                UiNodeKind::Output(output) => &mut output.label,
                UiNodeKind::Value(value) => &mut value.label,
                UiNodeKind::Scene(_)
                | UiNodeKind::InheritedInput(_)
                | UiNodeKind::Rule(_)
                | UiNodeKind::TableOfParticles(_)
                | UiNodeKind::Expression(_)
                | UiNodeKind::AudioLevels(_) => {
                    return Err(internal_error!(
                        "renaming node {}, which has no label",
                        self.node
                    ));
                }
            };
            *label = self.label.trim().to_owned();
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let (id, kind) = match available_node(ctx, Some(self.node)) {
            Ok(node) => node,
            Err(unavailable) => return unavailable,
        };
        if self.label.trim().is_empty() {
            return Availability::unavailable("a label cannot be empty");
        }
        match kind {
            UiNodeKind::Input(_) | UiNodeKind::Output(_) | UiNodeKind::Value(_) => {
                Availability::Available
            }
            UiNodeKind::Scene(_)
            | UiNodeKind::InheritedInput(_)
            | UiNodeKind::Rule(_)
            | UiNodeKind::TableOfParticles(_)
            | UiNodeKind::Expression(_)
            | UiNodeKind::AudioLevels(_) => Availability::unavailable(format!(
                "node {id} has no label of its own: only Input, Output and Value nodes do"
            )),
        }
    }

    fn display_name(&self) -> String {
        format!("Rename to {}", self.label)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetLabel {
    const RISK: Risk = Risk::Undoable;
}
