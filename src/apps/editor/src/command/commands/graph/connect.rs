use super::{connect_edits, require_nodes};
use crate::command::commands::{Placing, placed_node};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, WirePlug, input_id, output_id};
use coollab_formats::bridging;
use coollab_scenes::SceneInLibraryId;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::QuickFix;
use utils::{OptionExt, Result, internal_error};

/// Wire an output into an input. Every input holds one wire, so whatever
/// was plugged in before goes, in the same undo entry. A wire whose two
/// types do not plug is refused, with the nodes that could bridge it: pass
/// one as `fix` to place it between the two pins and wire both its sides.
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
    pub fix: Option<QuickFix>,
}

impl Command for Connect {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let Some(fix) = self.fix else {
            let wire = Wire {
                from: self.from,
                to: self.to,
            };
            for edit in connect_edits(ctx.document, wire) {
                ctx.apply(edit)?;
            }
            return Ok(CommandOutput::Nothing.into());
        };
        let bridge = place_bridge(ctx, fix, self.from, self.to)?;
        Ok(CommandOutput::Node(bridge).into())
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
        match (ctx.document.plug(self.from, self.to), self.fix) {
            (WirePlug::Allowed { .. } | WirePlug::RowsRead | WirePlug::Unknown, None) => {
                Availability::Available
            }
            (WirePlug::Allowed { .. } | WirePlug::RowsRead | WirePlug::Unknown, Some(_)) => {
                Availability::Unavailable {
                    reason: "that wire plugs as it is - leave `fix` out".to_owned(),
                }
            }
            (WirePlug::Refused { reason, fixes }, None) => Availability::Unavailable {
                reason: match fixes.as_slice() {
                    [] => format!("{reason} - wire an output of the type it takes"),
                    fixes => format!(
                        "{reason} - pass `fix` to insert one of: {}",
                        fixes
                            .iter()
                            .map(|fix| format!("`{}` ({})", fix_name(*fix), fix.label()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                },
            },
            (WirePlug::Refused { reason, fixes }, Some(fix)) if !fixes.contains(&fix) => {
                Availability::Unavailable {
                    reason: format!("{reason}, and {} does not bridge it", fix.label()),
                }
            }
            (WirePlug::Refused { .. }, Some(fix)) => match bridging(fix) {
                Some(_) => Availability::Available,
                None => Availability::Unavailable {
                    reason: format!("{} is not in this version yet", fix.label()),
                },
            },
        }
    }

    fn display_name(&self) -> String {
        match self.fix {
            None => "Connect".to_owned(),
            Some(fix) => format!("Connect through {}", fix.label()),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Connect {
    const RISK: Risk = Risk::Undoable;
}

/// How `fix` is written in a command's arguments.
fn fix_name(fix: QuickFix) -> String {
    serde_json::to_value(fix)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{fix:?}"))
}

/// Places the built-in scene bridging `fix` halfway between the UiNodes of
/// `from` and `to`, and wires `from` into its first input taking it and its
/// first output `to` takes into `to`. Returns the UiNode placed.
fn place_bridge(
    ctx: &mut CommandContext,
    fix: QuickFix,
    from: OutPin<NodeId>,
    to: InPin<NodeId>,
) -> Result<NodeId> {
    let scene = ctx
        .document
        .scene_of(to.node)
        .internal_context("bridging into a node of no scene, which availability refuses")?;
    let bridging = bridging(fix).with_internal_context(|| {
        format!("no scene bridges {fix:?}, which availability refuses")
    })?;
    let pos = {
        let at = |node: NodeId| ctx.document.node(node).map(|node| node.pos);
        let (from_pos, to_pos) = (at(from.node), at(to.node));
        from_pos
            .zip(to_pos)
            .map(|(a, b)| a.lerp(b, 0.5))
            .internal_context("bridging nodes that are gone, which availability refuses")?
    };
    let placing = Placing::Library(SceneInLibraryId::built_in(bridging));
    let authored = placed_node(ctx, &placing)?;
    let id = ctx.node_ids.mint();
    ctx.apply(Edit::AddNode {
        id,
        scene,
        authored,
        pos,
    })?;
    let interface = ctx
        .document
        .node(id)
        .and_then(|node| node.payload.interface())
        .cloned()
        .internal_context("the bridging node placed has no pins")?;
    let input = interface
        .positional_inputs()
        .map(|input| InPin {
            node: id,
            input: input_id(input.contract.id.as_str()),
        })
        .find(|input| is_allowed(&ctx.document.plug(from, *input)))
        .ok_or_else(|| internal_error!("{} takes nothing it bridges", bridging.label))?;
    let output = interface
        .outputs
        .iter()
        .map(|output| OutPin {
            node: id,
            output: output_id(output.contract.id.as_str()),
        })
        .find(|output| is_allowed(&ctx.document.plug(*output, to)))
        .ok_or_else(|| internal_error!("{} gives nothing it bridges", bridging.label))?;
    for wire in [Wire { from, to: input }, Wire { from: output, to }] {
        for edit in connect_edits(ctx.document, wire) {
            ctx.apply(edit)?;
        }
    }
    Ok(id)
}

fn is_allowed(plug: &WirePlug) -> bool {
    match plug {
        WirePlug::Allowed { .. } | WirePlug::RowsRead => true,
        WirePlug::Refused { .. } | WirePlug::Unknown => false,
    }
}
