//! What wiring an output into an input takes, as the compile reads it: the
//! input's type where its UiNode is placed with the wire
//! (`slots::Interface::placement`, which also answers an implicit map), then
//! `slots::plug` between the two pins. See `265-Wires in the Editor.md`.

use super::{Document, GraphSource, NodeId, input_id};
use crate::wire_conversion::short_label;
use egui_noodle::{InPin, OutPin, Wire};
use slots::{Conversion, Offer, Plug, PlugEnd, PlugTo, QuickFix, plug, refusal_error};
use utils::{Error, user_error};

/// What a wire from an output into an input takes.
#[derive(Clone, Debug)]
pub enum WirePlug {
    /// It plugs through what the offer offers, each part at its default
    /// unless the wire chooses another; nothing when the two types are the
    /// same.
    Allowed(Offer),
    /// The UiNode it feeds is applied to every row of what it carries (an
    /// implicit map).
    RowsRead,
    /// It does not plug: why, and the UiNodes that could bridge it.
    Refused { error: Error, fixes: Vec<QuickFix> },
    /// One of its pins is not known yet: its scene is missing, or does not
    /// load. Nothing to refuse it on.
    Unknown,
}

/// What a wire shown takes, as the projection keeps it.
#[derive(Clone, Debug)]
pub struct ProjectedPlug {
    /// Where the wire comes from: a wire from another output into the same
    /// input is another wire.
    from: OutPin<NodeId>,
    pub plug: WirePlug,
    /// What its badge reads: the parts chosen on it; `None` where it
    /// converts nothing a user chooses.
    pub badge: Option<String>,
}

impl WirePlug {
    /// Whether a wire may be drawn: allowed, or refused with a UiNode to
    /// bridge it, which the canvas offers on the drop, or not known yet.
    pub fn may_connect(&self) -> bool {
        match self {
            WirePlug::Allowed(_) | WirePlug::RowsRead | WirePlug::Unknown => true,
            WirePlug::Refused { fixes, .. } => !fixes.is_empty(),
        }
    }

    /// Whether it is known to plug: allowed, or reading rows.
    pub fn plugs(&self) -> bool {
        match self {
            WirePlug::Allowed(_) | WirePlug::RowsRead => true,
            WirePlug::Refused { .. } | WirePlug::Unknown => false,
        }
    }
}

impl Document {
    /// What wiring `from` into `to` takes - the wire there or not.
    pub fn compute_plug(&self, from: OutPin<NodeId>, to: InPin<NodeId>) -> WirePlug {
        if self.scene_of(from.node) != self.scene_of(to.node) {
            return WirePlug::Refused {
                error: user_error!("the two nodes are in different scenes")
                    .fix("wire two nodes of one scene"),
                fixes: Vec::new(),
            };
        }
        match self.graph_source_of(to.node) {
            Some(graph) => graph.compute_plug(from, to),
            None => WirePlug::Unknown,
        }
    }

    /// What the wire `wire`, shown, takes, as the projection keeps it;
    /// `None` once it is gone.
    pub fn projected_plug(&self, wire: Wire<NodeId>) -> Option<&ProjectedPlug> {
        self.graph_source_of(wire.to.node)?
            .plugs
            .get(&wire.to)
            .filter(|projected| projected.from == wire.from)
    }

    /// The conversion chosen on the wire into `to`; `None` while every
    /// part is at its default.
    pub fn wire_conversion(&self, to: InPin<NodeId>) -> Option<&Conversion> {
        self.graph_source_of(to.node)?.conversion(to)
    }

    /// Whether the document holds a wire into `to`, shown or not.
    pub fn holds_wire_into(&self, to: InPin<NodeId>) -> bool {
        self.graph_source_of(to.node)
            .is_some_and(|graph| graph.stored_wires.iter().any(|wire| wire.to == to))
    }

    fn graph_source_of(&self, node: NodeId) -> Option<&GraphSource> {
        self.scene(self.scene_of(node)?)?.graph_source()
    }
}

impl GraphSource {
    /// What wiring `from` into `to` takes, its UiNodes in this graph. The
    /// input's type is the one its UiNode takes once placed with the wire,
    /// its other inputs as they are wired: a generic one nothing is wired
    /// into yet stays at the type it declares, so a wire into one input is
    /// not refused for another left to wire.
    pub(super) fn compute_plug(&self, from: OutPin<NodeId>, to: InPin<NodeId>) -> WirePlug {
        let (Some(producer), Some(consumer)) = (
            self.graph.node(from.node).map(|node| &node.payload),
            self.graph.node(to.node).map(|node| &node.payload),
        ) else {
            return WirePlug::Unknown;
        };
        let (Some(from_interface), Some(to_interface)) =
            (producer.interface.as_deref(), consumer.interface.as_deref())
        else {
            return WirePlug::Unknown;
        };
        let Some(output) = producer.output_pin(from.output) else {
            return WirePlug::Unknown;
        };
        if let Some(implicit) = (consumer.scene_input(to.input))
            .filter(|slot| consumer.is_implicit_input(&slot.contract.id))
        {
            return WirePlug::Refused {
                error: user_error!(
                    "inside a particle scene, a renderer draws the scene's particles: nothing is wired into '{}'",
                    implicit.label()
                )
                .fix("wire into another input"),
                fixes: Vec::new(),
            };
        }
        let Some(input) = consumer.input_pin(to.input) else {
            // An input no wire feeds draws no pin: its placement with the
            // wire refuses it, as the compile's does.
            let refused = consumer.scene_input(to.input).and_then(|slot| {
                to_interface
                    .placement(|id| (*id == slot.contract.id).then(|| output.slot_type.clone()))
                    .err()
            });
            return match refused {
                Some(error) => WirePlug::Refused {
                    error,
                    fixes: Vec::new(),
                },
                None => WirePlug::Unknown,
            };
        };
        let wired_whole = input.path.member.is_root();
        let placement = to_interface.placement(|slot| {
            if wired_whole && *slot == input.path.slot {
                return Some(output.slot_type.clone());
            }
            let wired = self
                .graph
                .sources_of(InPin {
                    node: to.node,
                    input: input_id(slot.as_str()),
                })
                .next()
                .and_then(|source| {
                    let producer = &self.graph.node(source.node)?.payload;
                    Some(producer.output_pin(source.output)?.slot_type)
                });
            let contract = &to_interface.input(slot.as_str())?.contract;
            wired.or_else(|| contract.generic.then(|| contract.slot_type()))
        });
        let placement = match placement {
            Ok(placement) => placement,
            Err(error) => {
                return WirePlug::Refused {
                    error,
                    fixes: Vec::new(),
                };
            }
        };
        if wired_whole && placement.rows_read.contains_key(&input.path.slot) {
            return WirePlug::RowsRead;
        }
        let Some(to_type) = to_interface
            .input(input.path.slot.as_str())
            .and_then(|slot| slot.contract.bound_type(&placement.bound_types).ok())
            .and_then(|slot_type| slot_type.member_type(&input.path.member))
        else {
            return WirePlug::Unknown;
        };
        let to_end = PlugTo::of_input(&to_type, to_interface.input_contract_at(&input.path));
        let from_end = PlugEnd::of_output(
            &output.slot_type,
            from_interface.output_contract_at(&output.path),
        );
        match plug(from_end, to_end) {
            Plug::Allowed(offer) => WirePlug::Allowed(offer),
            Plug::Refused(refusal) => WirePlug::Refused {
                error: refusal_error(&output.slot_type, &to_type, &input.label, &refusal),
                fixes: refusal.fixes().to_vec(),
            },
        }
    }

    /// What each wire shown takes, again: after the placements settle, and
    /// whenever a conversion chosen on one changes.
    pub(super) fn project_plugs(&mut self) {
        self.plugs = self
            .graph
            .wires()
            .iter()
            .map(|wire| {
                let plug = self.compute_plug(wire.from, wire.to);
                let badge = match &plug {
                    WirePlug::Allowed(offer) => short_label(
                        offer.applied(self.conversion(wire.to)).conversion(),
                        offer.fit_domain(),
                    ),
                    WirePlug::RowsRead | WirePlug::Refused { .. } | WirePlug::Unknown => None,
                };
                (
                    wire.to,
                    ProjectedPlug {
                        from: wire.from,
                        plug,
                        badge,
                    },
                )
            })
            .collect();
    }
}
