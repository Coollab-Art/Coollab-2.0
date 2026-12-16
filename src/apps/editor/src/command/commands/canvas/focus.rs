use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use crate::node_graph::shown_nodes;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, user_error};

/// Brings nodes into view, moving the canvas there smoothly: every node,
/// the selection, or the nodes named, one hidden inside another as the one
/// showing it. The zoom changes only when it must -
/// the nodes do not fit, or are too small to read.
#[derive(Deserialize, JsonSchema)]
pub struct Focus {
    pub target: FocusTarget,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FocusTarget {
    All,
    Selection,
    Nodes(Vec<NodeId>),
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            target: FocusTarget::All,
        }
    }
}

impl Focus {
    fn nodes(&self, ctx: &CommandContext) -> Vec<NodeId> {
        match &self.target {
            FocusTarget::All => ctx
                .node_graph
                .shown_graph(ctx.document)
                .map(|graph| graph.nodes().map(|(id, _)| id).collect())
                .unwrap_or_default(),
            FocusTarget::Selection => (ctx.node_graph.canvas_selection(ctx.document))
                .map(|selection| selection.nodes.iter().copied().collect())
                .unwrap_or_default(),
            FocusTarget::Nodes(nodes) => shown_nodes(ctx.document, nodes),
        }
    }
}

impl Command for Focus {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let nodes = self.nodes(ctx);
        let canvas = &mut ctx.node_graph.canvas;
        let view = canvas
            .view_framing(nodes, 40.0, ctx.node_graph.style.zoom_range)
            .ok_or_else(|| {
                user_error!("none of these nodes has been drawn yet")
                    .fix("show the Nodes tab first")
            })?;
        canvas.animate_view_to(view);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(selection) = ctx.node_graph.canvas_selection(ctx.document) else {
            return Availability::nothing_to_do(
                "a Switcher's grid shows every clip and layer: it has no view to move",
            );
        };
        let has_nodes = match &self.target {
            FocusTarget::All => ctx
                .node_graph
                .shown_graph(ctx.document)
                .is_some_and(|graph| graph.nodes().next().is_some()),
            FocusTarget::Selection => !selection.nodes.is_empty(),
            FocusTarget::Nodes(nodes) => !nodes.is_empty(),
        };
        if has_nodes {
            return Availability::Available;
        }
        let reason = match self.target {
            FocusTarget::All => "the graph has no node",
            FocusTarget::Selection => "nothing is selected",
            FocusTarget::Nodes(_) => "no node was named",
        };
        Availability::unavailable(reason)
    }

    fn display_name(&self) -> String {
        match self.target {
            FocusTarget::All => "Show the whole graph".to_owned(),
            FocusTarget::Selection => "Show the selection".to_owned(),
            FocusTarget::Nodes(_) => "Show these nodes".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Focus {
    const RISK: Risk = Risk::NonDestructive;
}
