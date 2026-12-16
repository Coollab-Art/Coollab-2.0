use crate::command::commands::{ArchetypeParts, add_portable_nodes, require_graph_scene};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{PortableNodes, SceneId};
use egui::Pos2;
use egui_noodle::Selection;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use utils::Result;

// Why outside wires are dropped: `207-Project Document and Sync.md`.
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
        let added = add_portable_nodes(
            ctx,
            nodes,
            self.scene,
            offset,
            ArchetypeParts::Strip,
            &BTreeMap::new(),
            &BTreeSet::new(),
        )?;
        ctx.node_graph.show_scene(self.scene);
        ctx.node_graph
            .set_selection(ctx.document, Selection::of_nodes(added.into_values()));
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_graph_scene(ctx, self.scene)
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
