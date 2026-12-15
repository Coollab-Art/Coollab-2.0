use super::{connect_edits, into_wire_edits, require_place_at};
use crate::command::commands::{Placing, placed_kind, require_placeable_in};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    CommandQueue, Risk, StaticRisk,
};
use crate::document::{
    AuthoredUiNode, Edit, EntryInProject, NodeId, SceneId, StoredKind, UiNode, input_id, output_id,
};
use crate::node_graph::GraphContent;
use crate::placeable::{DanglingWire, PlaceAt, WireToFit, fit};
use egui::{Pos2, Rect};
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, user_error};

/// Place a node - from the library, or a scene of the project - as
/// `place_at` says, and select it: unwired; on the loose end of a wire
/// dropped in empty space, the output it came from feeding one of the node's
/// main inputs or the input it came from fed by its main output; or in the
/// middle of a wire, the nodes on either side sliding apart to make room
/// (`placeable::fit`). One undo entry for all of it.
#[derive(Deserialize, JsonSchema)]
pub struct AddNode {
    pub placing: Placing,
    pub place_at: PlaceAt,
    /// The main input a wire's source feeds, of those accepting it (a
    /// transition's From or To); the first one when left out. Only for a
    /// wire coming out of an output.
    #[serde(default)]
    pub input: Option<SlotId>,
}

impl Command for AddNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = add_node(ctx, &self.placing, self.place_at, self.input.as_ref())?;
        // What the user just made is what they want to set in the Inspector,
        // whichever end of a wire it landed on.
        ctx.node_graph.select_only(ctx.document, id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_place_at(ctx, Some(self.place_at)).and_then(|| {
            let Some(scene) = self.place_at.scene(ctx.document) else {
                return Availability::Available;
            };
            require_placeable_in(&self.placing, ctx, scene).and_then(|| {
                let is_wired = !matches!(self.place_at, PlaceAt::Free { .. });
                if let Placing::Scene(to_run) = &self.placing
                    && is_wired
                    && to_run.has_no_pins_yet(ctx)
                {
                    return Availability::unavailable(format!(
                        "{} is still being read: wire it in a moment",
                        self.placing.name()
                    ));
                }
                Availability::from(&wired_pins(
                    ctx,
                    &self.placing,
                    self.place_at,
                    self.input.as_ref(),
                ))
            })
        })
    }

    fn display_name(&self) -> String {
        let name = self.placing.name();
        match self.place_at {
            PlaceAt::Free { .. } => format!("Add node {name}"),
            PlaceAt::CompletingWire { .. } => format!("Add node {name} on the wire"),
            PlaceAt::IntoWire { .. } => format!("Insert node {name} into the wire"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddNode {
    const RISK: Risk = Risk::Undoable;
}

/// Places a UiNode of `placing` as `place_at` says, wired through `input`
/// ([`AddNode::input`]), and returns its id.
pub(in crate::command) fn add_node(
    ctx: &mut CommandContext,
    placing: &Placing,
    place_at: PlaceAt,
    input: Option<&SlotId>,
) -> Result<NodeId> {
    let pins = wired_pins(ctx, placing, place_at, input)?;
    let scene = (place_at.scene(ctx.document))
        .internal_context("placing a node where nothing is, which availability refuses")?;
    let id = ctx.node_ids.mint();
    let kind = placed_kind(ctx, placing, scene)?;
    match place_at {
        PlaceAt::Free { top_left, .. } => {
            ctx.apply(Edit::AddNode {
                id,
                scene,
                kind,
                pos: top_left,
            })?;
        }
        PlaceAt::CompletingWire { dangling, top_left } => {
            ctx.apply(Edit::AddNode {
                id,
                scene,
                kind,
                pos: top_left,
            })?;
            let wire = match dangling {
                DanglingWire::FromOutput(from) => Wire {
                    from,
                    to: InPin {
                        node: id,
                        input: input_id(pins.required_input()?.as_str()),
                    },
                },
                DanglingWire::ToInput(to) => Wire {
                    from: OutPin {
                        node: id,
                        output: output_id(pins.required_output()?.as_str()),
                    },
                    to,
                },
            };
            for edit in connect_edits(ctx.document, wire) {
                ctx.apply(edit)?;
            }
        }
        PlaceAt::IntoWire { wire, center } => {
            let rect = make_room(ctx, id, &kind, scene, wire, center)?;
            ctx.apply(Edit::AddNode {
                id,
                scene,
                kind,
                pos: rect.min,
            })?;
            let input = input_id(pins.required_input()?.as_str());
            let output = output_id(pins.required_output()?.as_str());
            for edit in into_wire_edits(ctx.document, wire, id, input, output) {
                ctx.apply(edit)?;
            }
        }
    }
    Ok(id)
}

/// Slides the UiNodes on either side of `wire` apart, to make room for the
/// UiNode `id` of `kind` centred on `center`, and answers the rect it takes.
fn make_room(
    ctx: &mut CommandContext,
    id: NodeId,
    kind: &StoredKind,
    scene: SceneId,
    wire: Wire<NodeId>,
    center: Pos2,
) -> Result<Rect> {
    let placed_in = (ctx.document.scene(scene))
        .and_then(EntryInProject::authored_spec)
        .internal_context("inserting into a wire of a scene that holds no graph")?;
    let (payload, derived) = UiNode::new(
        ctx.document.entries(),
        AuthoredUiNode::placing(kind.clone()),
        id,
        placed_in,
    );
    // Measured, not guessed: the slide-apart and the centring are only
    // right if the size is the one the UiNode is then drawn at.
    let size = {
        let mut scratch = CommandQueue::default();
        let no_updates = BTreeMap::new();
        let mut content = GraphContent::new(
            ctx.document,
            &no_updates,
            &mut scratch,
            Default::default(),
            Vec::new(),
            None,
            ctx.node_graph.theme,
            Some((id, &derived)),
        );
        ctx.node_graph.canvas.measure_node(
            ctx.ui,
            &mut content,
            id,
            &payload,
            &ctx.node_graph.style,
        )
    };
    let rect = Rect::from_center_size(center, size);
    let graph = ctx
        .document
        .scene_graph(scene)
        .internal_context("inserting into a wire of no scene")?;
    let moves = ctx
        .node_graph
        .canvas
        .make_room(graph, wire, rect, &ctx.node_graph.style);
    for node_move in moves {
        ctx.apply(Edit::MoveNode {
            id: node_move.id,
            to: node_move.to,
        })?;
    }
    Ok(rect)
}

/// The pins of a UiNode, not placed yet, that its wire goes through: the
/// input it is fed through and the output it feeds through.
struct WiredPins {
    input: Option<SlotId>,
    output: Option<SlotId>,
}

impl WiredPins {
    fn required_input(&self) -> Result<&SlotId> {
        (self.input.as_ref()).internal_context("a node fed by a wire through no input")
    }

    fn required_output(&self) -> Result<&SlotId> {
        (self.output.as_ref()).internal_context("a node feeding a wire through no output")
    }
}

/// [`WiredPins`] of a UiNode of `placing` placed as `place_at` says,
/// through `input` ([`AddNode::input`]); why it can't be placed so
/// otherwise.
fn wired_pins(
    ctx: &CommandContext,
    placing: &Placing,
    place_at: PlaceAt,
    input: Option<&SlotId>,
) -> Result<WiredPins> {
    let wire = match place_at {
        PlaceAt::Free { .. } => {
            return match input {
                None => Ok(WiredPins {
                    input: None,
                    output: None,
                }),
                Some(_) => Err(user_error!(
                    "`input` names an input fed by a wire, and the node is placed unwired"
                )
                .fix("leave `input` out")),
            };
        }
        PlaceAt::CompletingWire { dangling, .. } => WireToFit::Dangling(dangling),
        PlaceAt::IntoWire { wire, .. } => WireToFit::Between(wire),
    };
    let into = (place_at.scene(ctx.document))
        .internal_context("placing a node where nothing is, which availability refuses")?;
    if let Placing::Scene(to_run) = placing
        && to_run.has_no_pins_yet(ctx)
    {
        return Err(user_error!(
            "{} is still being read: its pins are not known yet",
            placing.name()
        )
        .fix("wire it in a moment, or place it unwired now"));
    }
    let interface =
        (placing.interface(ctx, into)).with_context(|| format!("{} is gone", placing.name()))?;
    let placed_in = placing.placed_in_dimension(ctx, into);
    let fits = fit(ctx.document, &interface, placed_in, wire).with_context(|| match wire {
        WireToFit::Dangling(_) => format!("{} cannot complete the wire", placing.name()),
        WireToFit::Between(_) => format!("{} cannot sit on the wire", placing.name()),
    });
    let fits = match wire {
        WireToFit::Dangling(_) => fits?,
        WireToFit::Between(_) => {
            fits.map_err(|error| error.fix("place it beside the wire instead"))?
        }
    };
    match wire {
        WireToFit::Dangling(DanglingWire::FromOutput(_)) => Ok(WiredPins {
            input: Some(fits.input(input)?),
            output: None,
        }),
        WireToFit::Dangling(DanglingWire::ToInput(_)) => match input {
            None => Ok(WiredPins {
                input: None,
                output: Some(fits.output()?),
            }),
            Some(_) => Err(user_error!(
                "`input` names an input of the new node, which a wire dropped from an input does not feed"
            )
            .fix("leave `input` out")),
        },
        WireToFit::Between(_) => Ok(WiredPins {
            input: Some(fits.input(input)?),
            output: Some(fits.output()?),
        }),
    }
}
