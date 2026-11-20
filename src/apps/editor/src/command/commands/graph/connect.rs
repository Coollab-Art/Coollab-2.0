use super::{connect_edits, require_nodes};
use crate::command::commands::{Placing, placed_kind};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, WirePlug, input_id, output_id};
use coollab_formats::scene_for_quick_fix;
use coollab_scenes::SceneInLibraryId;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::QuickFix;
use utils::{OptionExt, Result, internal_error};

/// Wire an output into an input. Every input holds one wire, so whatever
/// was plugged in before goes, in the same undo entry. A wire whose two
/// types do not plug is refused, with the nodes that could bridge it: pass
/// one as `quick_fix` to place it between the two pins and wire both its
/// sides.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Connect {
    #[schemars(with = "schema::OutPin")]
    pub from: OutPin<NodeId>,
    #[schemars(with = "schema::InPin")]
    pub to: InPin<NodeId>,
    /// The node to bridge a wire whose types do not plug, among those its
    /// refusal lists. Left out, the wire goes straight in.
    #[serde(default)]
    pub quick_fix: Option<QuickFix>,
}

impl Command for Connect {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let Some(quick_fix) = self.quick_fix else {
            let wire = Wire {
                from: self.from,
                to: self.to,
            };
            for edit in connect_edits(ctx.document, wire) {
                ctx.apply(edit)?;
            }
            return Ok(CommandOutput::Nothing.into());
        };
        let placed = place_quick_fix(ctx, quick_fix, self.from, self.to)?;
        Ok(CommandOutput::Node(placed).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.from.node == self.to.node {
            return Availability::Unavailable {
                reason: "a node cannot be wired into itself".to_owned(),
            };
        }
        if let unavailable @ Availability::Unavailable { .. } =
            require_nodes(ctx, [&self.from.node, &self.to.node])
        {
            return unavailable;
        }
        match (
            ctx.document.compute_plug(self.from, self.to),
            self.quick_fix,
        ) {
            (WirePlug::Allowed(_) | WirePlug::RowsRead | WirePlug::Unknown, None) => {
                Availability::Available
            }
            (WirePlug::Allowed(_) | WirePlug::RowsRead | WirePlug::Unknown, Some(_)) => {
                Availability::Unavailable {
                    reason: "that wire plugs as it is - leave `quick_fix` out".to_owned(),
                }
            }
            (WirePlug::Refused { error, fixes }, None) => Availability::Unavailable {
                reason: match fixes.as_slice() {
                    [] => format!(
                        "{} - {}",
                        error.headline(),
                        error
                            .fixes()
                            .first()
                            .map_or("wire an output of the type it takes", String::as_str)
                    ),
                    fixes => format!(
                        "{} - pass `quick_fix` to insert one of: {}",
                        error.headline(),
                        fixes
                            .iter()
                            .map(|fix| format!("`{}` ({})", fix.id(), fix.label()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                },
            },
            (WirePlug::Refused { error, fixes }, Some(quick_fix))
                if !fixes.contains(&quick_fix) =>
            {
                Availability::Unavailable {
                    reason: format!(
                        "{}, and {} does not bridge it",
                        error.headline(),
                        quick_fix.label()
                    ),
                }
            }
            (WirePlug::Refused { .. }, Some(quick_fix)) => match scene_for_quick_fix(quick_fix) {
                Some(_) => Availability::Available,
                None => Availability::Unavailable {
                    reason: format!("{} is not in this version yet", quick_fix.label()),
                },
            },
        }
    }

    fn display_name(&self) -> String {
        match self.quick_fix {
            None => "Connect".to_owned(),
            Some(quick_fix) => format!("Connect through {}", quick_fix.label()),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Connect {
    const RISK: Risk = Risk::Undoable;
}

/// Places the built-in scene `quick_fix` inserts halfway between the UiNodes
/// of `from` and `to`, and wires `from` into its first input taking it and
/// its first output `to` takes into `to`. Returns the UiNode placed.
fn place_quick_fix(
    ctx: &mut CommandContext,
    quick_fix: QuickFix,
    from: OutPin<NodeId>,
    to: InPin<NodeId>,
) -> Result<NodeId> {
    let scene = ctx
        .document
        .scene_of(to.node)
        .internal_context("bridging into a node of no scene, which availability refuses")?;
    let inserted = scene_for_quick_fix(quick_fix).with_internal_context(|| {
        format!("no scene bridges {quick_fix:?}, which availability refuses")
    })?;
    let pos = {
        let at = |node: NodeId| ctx.document.node(node).map(|node| node.pos);
        let (from_pos, to_pos) = (at(from.node), at(to.node));
        from_pos
            .zip(to_pos)
            .map(|(a, b)| a.lerp(b, 0.5))
            .internal_context("bridging nodes that are gone, which availability refuses")?
    };
    let placing = Placing::from(SceneInLibraryId::built_in(inserted));
    let kind = placed_kind(ctx, &placing, scene)?;
    let id = ctx.node_ids.mint();
    ctx.apply(Edit::AddNode {
        id,
        scene,
        kind,
        pos,
    })?;
    let interface = ctx
        .document
        .node(id)
        .and_then(|node| node.payload.interface())
        .cloned()
        .internal_context("the node a quick fix placed has no pins")?;
    let input = interface
        .positional_inputs()
        .map(|input| InPin {
            node: id,
            input: input_id(input.contract.id.as_str()),
        })
        .find(|input| ctx.document.compute_plug(from, *input).plugs())
        .ok_or_else(|| internal_error!("{} takes nothing it bridges", inserted.label))?;
    let output = interface
        .outputs
        .iter()
        .map(|output| OutPin {
            node: id,
            output: output_id(output.contract.id.as_str()),
        })
        .find(|output| ctx.document.compute_plug(*output, to).plugs())
        .ok_or_else(|| internal_error!("{} gives nothing it bridges", inserted.label))?;
    for wire in [Wire { from, to: input }, Wire { from: output, to }] {
        for edit in connect_edits(ctx.document, wire) {
            ctx.apply(edit)?;
        }
    }
    Ok(id)
}
