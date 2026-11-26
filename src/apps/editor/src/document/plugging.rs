//! What wiring an output into an input takes, as the compile reads it:
//! `slots::Interface::plug_into`, given the UiNodes' pins and what else is
//! wired. See `265-Wires in the Editor.md`.

use super::{Document, GraphSource, NodeId, input_id};
use crate::wire_conversion::short_label;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use slots::{
    Conversion, InputSlot, Interface, Offer, OutputSlotContract, PlugEnd, PlugInto, QuickFix,
    SlotId, SlotPath, SlotType,
};
use utils::{Error, Result, user_error};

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

impl From<PlugInto> for WirePlug {
    fn from(plug: PlugInto) -> Self {
        match plug {
            PlugInto::Allowed(offer) => WirePlug::Allowed(offer),
            PlugInto::RowsRead => WirePlug::RowsRead,
            PlugInto::Refused { error, fixes } => WirePlug::Refused { error, fixes },
        }
    }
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

    /// Why a wire not drawn yet may not be offered along it; `Ok` when it
    /// plugs, or one of its ends is not known yet, so nothing refuses it.
    pub fn verify_plugs_or_unknown(self) -> Result<()> {
        match self {
            WirePlug::Refused { error, .. } => Err(error),
            WirePlug::Allowed(_) | WirePlug::RowsRead | WirePlug::Unknown => Ok(()),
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

    /// Why the UiNode `node` can't be moved into `wire` through `input` and
    /// `output`: the wire's source must plug into `input`, and `output` into
    /// the wire's target.
    pub fn verify_move_into_wire(
        &self,
        node: NodeId,
        wire: Wire<NodeId>,
        input: InputId,
        output: OutputId,
    ) -> Result<()> {
        self.compute_plug(wire.from, InPin { node, input })
            .verify_plugs_or_unknown()?;
        self.compute_plug(OutPin { node, output }, wire.to)
            .verify_plugs_or_unknown()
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

    /// The type the output `from` gives; `None` while its UiNode's pins are
    /// not known.
    pub fn output_type(&self, from: OutPin<NodeId>) -> Option<SlotType> {
        Some(
            self.node(from.node)?
                .payload
                .output_pin(from.output)?
                .slot_type,
        )
    }

    /// The type the input `to` takes; `None` while its UiNode's pins are not
    /// known.
    pub fn input_type(&self, to: InPin<NodeId>) -> Option<SlotType> {
        Some(self.node(to.node)?.payload.input_pin(to.input)?.slot_type)
    }

    /// What wiring `from` into the input `input` of a UiNode of `interface`
    /// not placed yet takes, nothing else wired into it.
    pub fn plug_output_into_entry(
        &self,
        from: OutPin<NodeId>,
        interface: &Interface,
        input: &InputSlot,
    ) -> WirePlug {
        let Some(producer) = self.node(from.node).map(|node| &node.payload) else {
            return WirePlug::Unknown;
        };
        let (Some(from_interface), Some(output)) = (
            producer.interface.as_deref(),
            producer.output_pin(from.output),
        ) else {
            return WirePlug::Unknown;
        };
        let from_end = PlugEnd::of_output(
            &output.slot_type,
            from_interface.output_contract_at(&output.path),
        );
        let path = SlotPath::of_slot(input.contract.id.clone());
        (interface.plug_into(&path, &input.label(), from_end, |_| None)).into()
    }

    /// What wiring an output of a UiNode not placed yet, declared as
    /// `contract` and of `slot_type` where it would be placed, into `to`
    /// takes.
    pub fn plug_entry_output_into(
        &self,
        slot_type: &SlotType,
        contract: &OutputSlotContract,
        to: InPin<NodeId>,
    ) -> WirePlug {
        let from_end = PlugEnd::of_output(slot_type, Some(contract));
        match self.graph_source_of(to.node) {
            Some(graph) => graph.plug_end_into(from_end, to),
            None => WirePlug::Unknown,
        }
    }

    fn graph_source_of(&self, node: NodeId) -> Option<&GraphSource> {
        self.scene(self.scene_of(node)?)?.graph_source()
    }
}

impl GraphSource {
    /// What wiring `from` into `to`, its UiNodes in this graph, takes:
    /// [`Interface::plug_into`] at the UiNodes' pins and what else is wired.
    pub(super) fn compute_plug(&self, from: OutPin<NodeId>, to: InPin<NodeId>) -> WirePlug {
        let Some(producer) = self.graph.node(from.node).map(|node| &node.payload) else {
            return WirePlug::Unknown;
        };
        let (Some(from_interface), Some(output)) = (
            producer.interface.as_deref(),
            producer.output_pin(from.output),
        ) else {
            return WirePlug::Unknown;
        };
        let from_end = PlugEnd::of_output(
            &output.slot_type,
            from_interface.output_contract_at(&output.path),
        );
        self.plug_end_into(from_end, to)
    }

    /// What wiring the end `from` into `to`, its UiNode in this graph,
    /// takes, whether or not a UiNode of the graph gives it.
    pub(super) fn plug_end_into(&self, from: PlugEnd<'_>, to: InPin<NodeId>) -> WirePlug {
        let Some(consumer) = self.graph.node(to.node).map(|node| &node.payload) else {
            return WirePlug::Unknown;
        };
        let Some(to_interface) = consumer.interface.as_deref() else {
            return WirePlug::Unknown;
        };
        let Some(input) = consumer.input_pin(to.input) else {
            // An input no wire feeds draws no pin: its placement with the
            // wire refuses it, as the compile's does.
            let refused = consumer.scene_input(to.input).and_then(|slot| {
                to_interface
                    .placement(|id| (*id == slot.contract.id).then(|| from.slot_type.clone()))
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
        let wired = |slot: &SlotId| {
            let source = (self.graph)
                .sources_of(InPin {
                    node: to.node,
                    input: input_id(slot.as_str()),
                })
                .next()?;
            let producer = &self.graph.node(source.node)?.payload;
            Some(producer.output_pin(source.output)?.slot_type)
        };
        to_interface
            .plug_into(&input.path, &input.label, from, wired)
            .into()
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
