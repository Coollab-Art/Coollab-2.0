use super::require_nodes;
use crate::command::commands::add_again_under_id;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, NodeId, input_id};
use coollab_formats::ui_graph::{OwnedAs, Owner, owned_id};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::{OptionExt, Result, user_error};

/// Show a node wired only into one input taking a function inside that input, as a scene picked
/// for it is: hidden from the canvas, its inputs set in the inspector of the node it feeds.
#[derive(Deserialize, JsonSchema, Clone, Hash)]
#[serde(deny_unknown_fields)]
pub struct CollapseIntoInput {
    pub node: NodeId,
}

impl Command for CollapseIntoInput {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let owner = collapsed_into(ctx.document, self.node)?;
        let scene = (ctx.document.node(self.node))
            .and_then(|node| node.payload.scene())
            .with_internal_context(|| format!("collapsing node {}, placing no scene", self.node))?;
        let (owner_node, input) = owner.fed().internal_context("collapsing into no input")?;
        // Derived, as the id of every UiNode an input owns is.
        let id = owned_id(owner_node, input, scene);
        add_again_under_id(ctx, self.node, id, |node| node.owner = Some(owner))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.node(self.node).is_none() {
            return require_nodes(ctx, [&self.node]);
        }
        match collapsed_into(ctx.document, self.node) {
            Ok(_) => Availability::Available,
            Err(error) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        "Collapse into the input it feeds".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for CollapseIntoInput {
    const RISK: Risk = Risk::Undoable;
}

/// The input the UiNode `id` would be owned by, collapsed: the one input it is wired into, which
/// takes or places a function. A user error saying why it can't be collapsed otherwise.
fn collapsed_into(document: &Document, id: NodeId) -> Result<Owner> {
    let node = document
        .node(id)
        .with_internal_context(|| format!("node {id} is gone"))?;
    if node.payload.owner().is_some() {
        return Err(user_error!("it is already shown inside the input it feeds")
            .fix("edit it in the inspector of the node it feeds"));
    }
    if node.payload.kind().as_placed_scene().is_none() {
        return Err(
            user_error!("only a node placing a scene can be shown inside an input")
                .fix("wire a node placing a scene into the input instead"),
        );
    }
    let wires = document.wires_of(id);
    // What a hidden UiNode's inputs are wired from would be hidden with it.
    if wires.iter().any(|wire| wire.to.node == id) {
        return Err(user_error!("something is wired into it").fix("remove the wires into it first"));
    }
    let [wire] = wires[..] else {
        return Err(user_error!("it is not wired into exactly one input")
            .fix("keep a single wire out of it, into an input taking a function"));
    };
    let owner = (document.node(wire.to.node))
        .with_internal_context(|| format!("node {id} is wired into a node gone"))?;
    let owner = &owner.payload;
    let is_this_input = |slot: &SlotId| input_id(slot.as_str()) == wire.to.input;
    let function_input =
        (owner.function_inputs()).find(|(slot, _)| is_this_input(&slot.contract.id));
    let placing = (document.inputs_placing_a_function(wire.to.node).into_iter())
        .find(|slot| is_this_input(&slot.contract.id));
    let input = match (function_input, placing) {
        (Some((slot, _)), _) | (None, Some(slot)) => slot.contract.id.clone(),
        (None, None) => {
            return Err(user_error!("the input it is wired into takes no function")
                .fix("wire it into an input taking a function, then collapse it"));
        }
    };
    Ok(Owner::Input {
        node: wire.to.node,
        input,
        kind: OwnedAs::Picked,
    })
}
