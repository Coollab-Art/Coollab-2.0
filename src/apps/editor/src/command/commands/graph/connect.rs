use super::{connect_edits, require_nodes};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::document::NodeId;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Wire an output into an input. Every input holds one wire, so whatever
/// was plugged in before goes, in the same undo entry.
#[derive(Deserialize, JsonSchema)]
pub struct Connect {
    #[schemars(with = "schema::OutPin")]
    pub from: OutPin<NodeId>,
    #[schemars(with = "schema::InPin")]
    pub to: InPin<NodeId>,
}

impl Command for Connect {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let wire = Wire {
            from: self.from,
            to: self.to,
        };
        for edit in connect_edits(ctx.document, wire) {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.from.node == self.to.node {
            return Availability::Unavailable {
                reason: "a node cannot be wired into itself".to_owned(),
            };
        }
        require_nodes(ctx, [&self.from.node, &self.to.node])
    }

    fn display_name(&self) -> String {
        "Connect".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Connect {
    const MUTATES: Mutates = Mutates::Document;
}
