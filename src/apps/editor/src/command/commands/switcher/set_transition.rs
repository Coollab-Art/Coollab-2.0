use crate::command::commands::ensure_copy;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredNode, Edit, NodeId};
use compiler_frontend::scene_library::LibraryEntryId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Choose what a switcher crossfades with on every switch. `None` cuts.
#[derive(Deserialize, JsonSchema)]
pub struct SetTransition {
    pub node: NodeId,
    pub definition: Option<LibraryEntryId>,
}

impl Command for SetTransition {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let transition = match &self.definition {
            Some(definition) => Some(ensure_copy(ctx, definition)?),
            None => None,
        };
        let switcher = super::switcher_at(ctx, self.node)?;
        if switcher.transition == transition {
            return Ok(CommandOutput::Nothing.into());
        }
        let mut switcher = switcher.clone();
        switcher.transition = transition;
        ctx.apply(Edit::SetAuthored {
            id: self.node,
            authored: AuthoredNode::Switcher(switcher),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let Some(id) = &self.definition {
            let Some(entry) = ctx.library.find(id) else {
                return super::missing_definition(id);
            };
            if !entry.definition.is_transition() {
                return Availability::Unavailable {
                    reason: format!(
                        "{} is not a transition - one takes a startImage, an endImage and a progress",
                        id.name
                    ),
                };
            }
        }
        super::require_switcher(ctx, self.node)
    }

    fn display_name(&self) -> String {
        match &self.definition {
            Some(definition) => format!("Set transition to {}", definition.name),
            None => "Remove the transition".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetTransition {
    const RISK: Risk = Risk::Undoable;
}
