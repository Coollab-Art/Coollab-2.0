use schemars::JsonSchema;
use serde::Deserialize;
use crate::command::schema;
use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput};
use crate::document::{ClassicalNode, Edit, GraphNode};
use compiler_frontend::nodeslib::NodeDefinitionId;
use egui::Pos2;
use utils::Result;

/// Place a node from the library, unwired, and select it.
#[derive(Deserialize, JsonSchema)]
pub struct AddNode {
    pub definition: NodeDefinitionId,
    /// Graph space, the node's top-left corner.
    #[schemars(with = "schema::Xy")]
    pub pos: Pos2,
}

impl Command for AddNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        let id = ctx.node_ids.mint();
        ctx.apply(Edit::AddNode {
            id,
            payload: GraphNode::Classical(ClassicalNode {
                definition: self.definition,
            }),
            pos: self.pos,
        })?;
        // What the user just made is what they want to see.
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.library.find(&self.definition).is_some() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: format!(
                    "no node named {} in the library - check the file exists under res/Nodes",
                    self.definition.name
                ),
            }
        }
    }

    fn display_name(&self) -> String {
        format!("Add node {}", self.definition.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}
