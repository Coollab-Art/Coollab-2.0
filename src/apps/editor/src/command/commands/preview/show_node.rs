use crate::command::commands::graph::available_node;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Preview this node: show what it gives rather than its scene's output,
/// to inspect a step while building the scene, until `preview.show_output`.
/// Shows its scene on the canvas.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowNode {
    /// The selected node when left out.
    #[serde(default)]
    pub node: Option<NodeId>,
}

impl Command for ShowNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (node, _) = available_node(ctx, self.node)
            .ok()
            .internal_context("previewing no node, which availability refuses")?;
        let scene = ctx
            .document
            .scene_of(node)
            .with_internal_context(|| format!("previewing node {node}, which is in no scene"))?;
        ctx.node_graph.show_scene(scene);
        ctx.node_graph.preview_node(node);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let (id, _) = match available_node(ctx, self.node) {
            Ok(node) => node,
            Err(unavailable) => return unavailable,
        };
        let gives_something = ctx
            .document
            .node(id)
            .is_some_and(|node| !node.payload.output_pins().is_empty());
        match gives_something {
            true => Availability::Available,
            false => Availability::Unavailable {
                reason: format!("node {id} gives nothing to preview: it has no output"),
            },
        }
    }

    fn display_name(&self) -> String {
        "Preview this node".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// What the preview shows is the editor's, not the project's.
impl StaticRisk for ShowNode {
    const RISK: Risk = Risk::NonDestructive;
}
