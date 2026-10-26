use crate::command::commands::add_portable_nodes;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{PortableNodes, SceneId};
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add the nodes `text` holds - what `graph.copy` put on the clipboard - to
/// a scene, their top-left corner at `at`, and select them. Only the wires
/// between them come along. Every node gets a fresh id, so the same text can
/// be pasted twice.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Paste {
    pub scene: SceneId,
    /// Graph space.
    #[schemars(with = "schema::Xy")]
    pub at: Pos2,
    pub text: String,
}

impl Command for Paste {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let nodes = PortableNodes::from_clipboard_text(&self.text)?;
        let offset = nodes
            .top_left()
            .map_or(egui::Vec2::ZERO, |top_left| self.at - top_left);
        let added = add_portable_nodes(ctx, nodes, self.scene, offset)?;
        ctx.node_graph.show_scene(self.scene);
        ctx.node_graph.set_selection(added.into_values().collect());
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.document.scene(self.scene) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: format!("scene {} is no longer in the project", self.scene),
            },
        }
    }

    fn display_name(&self) -> String {
        "Paste".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Paste {
    const RISK: Risk = Risk::Undoable;
}
