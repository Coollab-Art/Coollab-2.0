//! What wiring an output into an input takes, as the compile reads it:
//! `slots::Interface::plug_into`, given the UiNodes' pins and what else is
//! wired. See `265-Wires in the Editor.md`.

use super::{Derived, Document, GraphSource, NestedPlacement, NodeId, Placement, input_id};
use crate::wire_conversion::wire_badge;
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use slots::{
    Arriving, Bridge, Conversion, Dimension, InputSlot, InputSlotContract, Interface, Offer,
    OutputSlotContract, PassableScene, PlugEnd, PlugInto, QuickFix, ReadAsFunction, SlotId,
    SlotPath, SlotType, UnplugSourceInput, UserWires, ValueRange, refusal_error,
};
use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use utils::{Error, Result, user_error};

/// What a wire from an output into an input takes.
#[derive(Clone, Debug)]
pub enum WirePlug {
    /// It plugs through what the offer offers, each part at its default
    /// unless the wire chooses another; nothing when the two types are the
    /// same.
    Allowed(Offer),
    /// It plugs through the scenes of `bridge`, placed as UiNodes the wire owns, then what `offer`
    /// offers (`slots::Plug::Bridged`).
    Bridged { bridge: Bridge, offer: Offer },
    /// It does not plug: why, and the UiNodes that could be inserted between its ends.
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
    /// The inputs of its source taking the arguments of the function it reads its source as, in
    /// place of its value (`slots::Interface::read_as_function_by`); `None` where it reads its
    /// value.
    pub function_arguments: Option<Vec<SlotId>>,
    /// What its badge reads: the parts chosen on it; `None` where it
    /// converts nothing a user chooses.
    pub badge: Option<String>,
}

impl From<PlugInto> for WirePlug {
    fn from(plug: PlugInto) -> Self {
        match plug {
            PlugInto::Allowed(offer) => WirePlug::Allowed(offer),
            PlugInto::Bridged { bridge, offer } => WirePlug::Bridged { bridge, offer },
            PlugInto::Refused { error, fixes } => WirePlug::Refused { error, fixes },
        }
    }
}

impl WirePlug {
    /// Whether a wire may be drawn: allowed, or refused with a UiNode to
    /// insert on it or an input of its source to unplug, which the canvas
    /// offers on the drop, or not known yet.
    pub fn may_connect(&self) -> bool {
        match self {
            WirePlug::Allowed(_) | WirePlug::Bridged { .. } | WirePlug::Unknown => true,
            WirePlug::Refused { fixes, .. } => {
                !fixes.is_empty() || self.input_to_unplug().is_some()
            }
        }
    }

    /// The input of the wire's source whose wire, once removed, lets it plug: the input of a scene
    /// passed as a function taking an argument, a value wired into it (`slots::UnplugSourceInput`).
    pub fn input_to_unplug(&self) -> Option<&SlotId> {
        match self {
            WirePlug::Refused { error, .. } => {
                error.find::<UnplugSourceInput>().map(|unplug| &unplug.0)
            }
            WirePlug::Allowed(_) | WirePlug::Bridged { .. } | WirePlug::Unknown => None,
        }
    }

    /// Why a wire not drawn yet may not be offered along it; `Ok` when it
    /// plugs, or one of its ends is not known yet, so nothing refuses it.
    pub fn verify_plugs_or_unknown(self) -> Result<()> {
        match self {
            WirePlug::Refused { error, .. } => Err(error),
            WirePlug::Allowed(_) | WirePlug::Bridged { .. } | WirePlug::Unknown => Ok(()),
        }
    }

    /// Whether it is known to plug.
    pub fn plugs(&self) -> bool {
        match self {
            WirePlug::Allowed(_) | WirePlug::Bridged { .. } => true,
            WirePlug::Refused { .. } | WirePlug::Unknown => false,
        }
    }

    /// What it offers to convert what reaches its input by: through a bridge, its last scene's
    /// output. `None` where it does not plug.
    pub fn offer(&self) -> Option<&Offer> {
        match self {
            WirePlug::Allowed(offer) | WirePlug::Bridged { offer, .. } => Some(offer),
            WirePlug::Refused { .. } | WirePlug::Unknown => None,
        }
    }

    /// The bridge it plugs through, if it does.
    pub fn bridge(&self) -> Option<Bridge> {
        match self {
            WirePlug::Bridged { bridge, .. } => Some(*bridge),
            WirePlug::Allowed(_) | WirePlug::Refused { .. } | WirePlug::Unknown => None,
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

    /// The span the control of the input `to` shows, when it has both ends: what a percentage
    /// wired into it is remapped onto, copied onto the wire when connected. `None` for a member of
    /// a split pin, which no control edits on its own.
    pub fn input_shown_range(&self, to: InPin<NodeId>) -> Option<ValueRange> {
        let derived = self.derived(to.node)?;
        (derived.scene_input(to.input)?)
            .display_range(derived.dimension())
            .both_ends()
    }

    /// What `wire`, new, stores once connected: from a percentage into an input showing a range,
    /// that range copied onto it ([`Offer::choice_on_plugging`]); `None` where it stores nothing.
    pub fn conversion_on_plugging(&self, wire: Wire<NodeId>) -> Option<Conversion> {
        // Checked before the plug, which only a percentage's wire needs computed.
        let Some(SlotType::Leaf(source)) = self.output_type(wire.from) else {
            return None;
        };
        source.value_type().percentage_range()?;
        let shown_range = self.input_shown_range(wire.to)?;
        let plug = self.compute_plug(wire.from, wire.to);
        plug.offer()?.choice_on_plugging(shown_range)
    }

    /// Whether the graph shows `wire`: the document also holds wires it hides, from an output
    /// their source no longer has.
    pub fn shows_wire(&self, wire: Wire<NodeId>) -> bool {
        (self.graph_of(wire.to.node)).is_some_and(|graph| graph.wires().contains(&wire))
    }

    /// Whether the graph shows a wire into `to`: the document also holds wires it hides
    /// ([`Self::holds_wire_into`]).
    pub fn shows_wire_into(&self, to: InPin<NodeId>) -> bool {
        (self.graph_of(to.node)).is_some_and(|graph| graph.wires().iter().any(|wire| wire.to == to))
    }

    /// Whether the document holds a wire into `to`, shown or not.
    pub fn holds_wire_into(&self, to: InPin<NodeId>) -> bool {
        self.wire_into(to).is_some()
    }

    /// The wire the document holds into `to`, shown or not.
    pub fn wire_into(&self, to: InPin<NodeId>) -> Option<Wire<NodeId>> {
        (self.graph_source_of(to.node)?.held_wires()).find(|wire| wire.to == to)
    }

    /// The placement nested in `to.node`, a UiNode or a placement, as the function of the input
    /// `to`.
    pub fn nested_into(&self, to: InPin<NodeId>) -> Option<NodeId> {
        let (_, nested) = (self.nested_in_inputs_of(to.node)?.iter())
            .find(|(input, _)| input_id(input.as_str()) == to.input)?;
        Some(NodeId::placing(nested.placement.id))
    }

    /// The wires the document holds into or out of `node`, shown or not.
    pub fn wires_of(&self, node: NodeId) -> Vec<Wire<NodeId>> {
        let Some(source) = self.graph_source_of(node) else {
            return Vec::new();
        };
        (source.held_wires())
            .filter(|wire| wire.from.node == node || wire.to.node == node)
            .collect()
    }

    /// The type the output `from` gives; `None` while its UiNode's pins are
    /// not known.
    pub fn output_type(&self, from: OutPin<NodeId>) -> Option<SlotType> {
        Some(
            self.node(from.node)?
                .payload
                .derived()
                .output_pin(from.output)?
                .slot_type
                .clone(),
        )
    }

    /// What the output `from` gives ([`Self::output_type`]), and the encoding it arrives in where
    /// its UiNode's placement knows it (`Derived::output_encoding`).
    pub fn output_arriving(&self, from: OutPin<NodeId>) -> Option<Arriving> {
        let producer = &self.node(from.node)?.payload;
        Some(Arriving {
            slot_type: producer
                .derived()
                .output_pin(from.output)?
                .slot_type
                .clone(),
            encoding: producer.derived().output_encoding(from.output),
            conversion: None,
        })
    }

    /// The type the input `to` takes; `None` while its UiNode's pins are not
    /// known.
    pub fn input_type(&self, to: InPin<NodeId>) -> Option<SlotType> {
        Some(
            self.node(to.node)?
                .payload
                .derived()
                .input_pin(to.input)?
                .slot_type
                .clone(),
        )
    }

    /// What wiring `from` into the input `input` of a UiNode of `interface`
    /// not placed yet takes, nothing else wired into it, its placement binding its pins following
    /// the dimension to `placed_in`, when given.
    pub fn plug_output_into_entry(
        &self,
        from: OutPin<NodeId>,
        interface: &Interface,
        placed_in: Option<Dimension>,
        input: &InputSlot,
    ) -> WirePlug {
        let Some(graph) = self.graph_source_of(from.node) else {
            return WirePlug::Unknown;
        };
        let passable = graph.passable_scene(from.node);
        let Some(from_end) = graph.output_end(from, passable.as_ref()) else {
            return WirePlug::Unknown;
        };
        let path = SlotPath::of_slot(input.contract.id.clone());
        let label = input.label(placed_in.unwrap_or(Dimension::Two));
        match from_end.function_read_by(Some(&input.contract), &label) {
            Ok(read) => {
                let end = from_end.end(read.as_ref());
                (interface.plug_into(&path, &label, end, placed_in, |_| None)).into()
            }
            Err((error, fixes)) => WirePlug::Refused { error, fixes },
        }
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
        let from_end = OutputEnd {
            slot_type: slot_type.clone(),
            contract: Some(contract),
            passable: None,
        };
        match self.graph_source_of(to.node) {
            Some(graph) => graph.plug_end_into(&from_end, to).0,
            None => WirePlug::Unknown,
        }
    }

    pub(super) fn graph_source_of(&self, node: NodeId) -> Option<&GraphSource> {
        self.scene(self.scene_of(node)?)?.graph_source()
    }
}

impl GraphSource {
    /// What wiring `from` into `to`, its UiNodes in this graph, takes:
    /// [`Interface::plug_into`] at the UiNodes' pins and what else is wired.
    pub(super) fn compute_plug(&self, from: OutPin<NodeId>, to: InPin<NodeId>) -> WirePlug {
        let passable = self.passable_scene(from.node);
        self.plug_and_function_arguments(from, to, passable.as_ref())
            .0
    }

    /// What wiring `from` into `to` takes, and the arguments of the function the wire reads its
    /// source as, if it does: `passable` is its UiNode's scene ([`Self::passable_scene`]).
    fn plug_and_function_arguments(
        &self,
        from: OutPin<NodeId>,
        to: InPin<NodeId>,
        passable: Option<&PassableScene>,
    ) -> (WirePlug, Option<Vec<SlotId>>) {
        match self.output_end(from, passable) {
            Some(from_end) => self.plug_end_into(&from_end, to),
            None => (WirePlug::Unknown, None),
        }
    }

    /// The scene of the UiNode `node`, as what a wire out of it may read it as; `None` while its
    /// UiNode's pins are not known.
    fn passable_scene(&self, node: NodeId) -> Option<PassableScene<'_>> {
        let producer = &self.node(node)?.payload;
        Some(PassableScene {
            interface: producer.derived().interface()?,
            label: producer.node.label(node),
            user_wires: &producer.derived().user_wires,
        })
    }

    /// What the output `from` of a UiNode of this graph gives, as a wire out of it reads it -
    /// as a function of some of its inputs too, as the compile passes it, its UiNode's scene being
    /// `passable`; `None` while its UiNode's pins are not known.
    fn output_end<'a>(
        &'a self,
        from: OutPin<NodeId>,
        passable: Option<&'a PassableScene<'a>>,
    ) -> Option<OutputEnd<'a>> {
        let producer = &self.node(from.node)?.payload;
        let interface = producer.derived().interface()?;
        let output = producer.derived().output_pin(from.output)?;
        Some(OutputEnd {
            contract: interface.output_contract_at(&output.path),
            slot_type: output.slot_type.clone(),
            passable: passable.filter(|_| output.path.member.is_root()),
        })
    }

    /// What the user wired into each input of each UiNode (`Derived::user_wires`).
    fn project_user_wires(&mut self) {
        let sources: BTreeMap<InPin<NodeId>, OutPin<NodeId>> = (self.graph.wires().iter())
            .map(|wire| (wire.to, wire.from))
            .collect();
        let is_owned = |node: NodeId| {
            (self.node(node)).is_some_and(|node| node.payload.node.owner().is_some())
        };
        let user_wires: Vec<(NodeId, UserWires)> = (self.nodes())
            .filter_map(|(node, placed)| {
                let interface = placed.payload.derived().interface()?;
                let wired = (interface.inputs.iter()).filter_map(|input| {
                    let id = &input.contract.id;
                    let input = input_id(id.as_str());
                    let from = *sources.get(&InPin { node, input })?;
                    (!is_owned(from.node)).then_some(())?;
                    Some((id.clone(), self.output_type(from)?))
                });
                Some((node, UserWires::new(wired)))
            })
            .collect();
        for (node, user_wires) in user_wires {
            if let Some(node) = self.graph.node_mut(node) {
                let (derived, _) = node.payload.derived_mut();
                derived.user_wires = user_wires;
            }
        }
    }

    /// What arrives into the input `slot` of the UiNode `node` from what is wired whole into it,
    /// as its placement reads it ([`Self::output_arriving`]), with the conversion chosen on the
    /// wire: the wire into its own pin, not one into a member of it, whose pin has an id of its
    /// own.
    pub(super) fn wired_arriving(&self, node: NodeId, slot: &SlotId) -> Option<Arriving> {
        let from = self.source_of(node, slot)?;
        let to = InPin {
            node,
            input: input_id(slot.as_str()),
        };
        Some(Arriving {
            conversion: self.conversion(to).cloned(),
            ..self.output_arriving(from)?
        })
    }

    /// What the output `from` of a UiNode of this graph gives ([`Self::output_type`]), and the
    /// encoding it arrives in where its placement knows it (`Derived::output_encoding`).
    pub(super) fn output_arriving(&self, from: OutPin<NodeId>) -> Option<Arriving> {
        let producer = &self.node(from.node)?.payload;
        Some(Arriving {
            slot_type: producer
                .derived()
                .output_pin(from.output)?
                .slot_type
                .clone(),
            encoding: producer.derived().output_encoding(from.output),
            conversion: None,
        })
    }

    /// The output wired whole into the input `slot` of the UiNode `node`, as its placement
    /// reads it ([`Self::wired_arriving`]).
    pub(super) fn source_of(&self, node: NodeId, slot: &SlotId) -> Option<OutPin<NodeId>> {
        let input = input_id(slot.as_str());
        self.graph.sources_of(InPin { node, input }).next()
    }

    /// The type the output `from` of a UiNode of this graph gives; `None` while its pins are not
    /// known.
    pub(super) fn output_type(&self, from: OutPin<NodeId>) -> Option<SlotType> {
        let producer = &self.node(from.node)?.payload;
        Some(
            producer
                .derived()
                .output_pin(from.output)?
                .slot_type
                .clone(),
        )
    }

    /// What wiring the end `from` into `to`, its UiNode in this graph,
    /// takes, whether or not a UiNode of the graph gives it, and the arguments of the function the
    /// wire reads `from` as, if it does.
    fn plug_end_into(
        &self,
        from: &OutputEnd<'_>,
        to: InPin<NodeId>,
    ) -> (WirePlug, Option<Vec<SlotId>>) {
        let Some(consumer) = self.node(to.node).map(|node| &node.payload) else {
            return (WirePlug::Unknown, None);
        };
        let Some(to_interface) = consumer.derived().interface() else {
            return (WirePlug::Unknown, None);
        };
        let Some(input) = consumer.derived().input_pin(to.input) else {
            // An input no wire feeds draws no pin: its placement with the
            // wire refuses it, as the compile's does.
            let refused = consumer.derived().scene_input(to.input).and_then(|slot| {
                to_interface
                    .binding(consumer.derived().rule_dimension(), |id| {
                        // Whether it refuses the wire depends on no encoding.
                        (*id == slot.contract.id)
                            .then(|| Arriving::encoding_unknown(from.slot_type.clone()))
                    })
                    .err()
            });
            let plug = match refused {
                Some(error) => WirePlug::Refused {
                    error,
                    fixes: Vec::new(),
                },
                None => WirePlug::Unknown,
            };
            return (plug, None);
        };
        let reader = to_interface.input_contract_at(&input.path);
        let read = match from.function_read_by(reader, &input.label) {
            Ok(read) => read,
            Err((error, fixes)) => return (WirePlug::Refused { error, fixes }, None),
        };
        let plug = to_interface.plug_into(
            &input.path,
            &input.label,
            from.end(read.as_ref()),
            consumer.derived().rule_dimension(),
            |slot| self.wired_arriving(to.node, slot),
        );
        (plug.into(), read.map(|function| function.arguments))
    }

    /// What each wire shown takes, again: after the placements settle, and
    /// whenever a conversion chosen on one changes. Then which inputs of each UiNode are the
    /// arguments of the function every wire out of it reads it as.
    pub(super) fn project_plugs(&mut self) {
        self.project_user_wires();
        self.plugs = self
            .graph
            .wires()
            .iter()
            .map(|wire| {
                let passable = self.passable_scene(wire.from.node);
                let (plug, function_arguments) =
                    self.plug_and_function_arguments(wire.from, wire.to, passable.as_ref());
                // A wire into a UiNode missing gets no badge.
                let badge =
                    (plug.offer().zip(self.node(wire.to.node))).and_then(|(offer, node)| {
                        let dimension = node.payload.derived().dimension();
                        let reads_function = function_arguments.is_some();
                        let converted =
                            wire_badge(offer, reads_function, self.conversion(wire.to), dimension);
                        match (plug.bridge(), converted) {
                            (Some(bridge), Some(converted)) => {
                                Some(format!("{}, {converted}", bridge.label()))
                            }
                            (Some(bridge), None) => Some(bridge.label().to_owned()),
                            (None, converted) => converted,
                        }
                    });
                (
                    wire.to,
                    ProjectedPlug {
                        from: wire.from,
                        plug,
                        function_arguments,
                        badge,
                    },
                )
            })
            .collect();
        self.project_function_arguments();
    }

    /// The inputs of each UiNode taking the arguments of the function every wire out of it reads
    /// it as: the intersection of the arguments each wire reads, none where one reads its value,
    /// which reads them as they are.
    fn project_function_arguments(&mut self) {
        let mut arguments: BTreeMap<NodeId, Option<BTreeSet<SlotId>>> = BTreeMap::new();
        for projected in self.plugs.values() {
            let wire_arguments = projected.function_arguments.as_ref();
            match arguments.entry(projected.from.node) {
                Entry::Vacant(vacant) => {
                    vacant.insert(wire_arguments.map(|ids| ids.iter().cloned().collect()));
                }
                // A wire reading its value leaves none.
                Entry::Occupied(mut kept) => match (kept.get_mut(), wire_arguments) {
                    (Some(kept), Some(wire)) => kept.retain(|id| wire.contains(id)),
                    (kept, _) => *kept = None,
                },
            }
        }
        for (id, node) in self.graph.nodes_mut() {
            let (derived, _) = node.payload.derived_mut();
            derived.function_arguments = (arguments.remove(&id).flatten()).unwrap_or_default();
            let (holder, nested) = node.payload.derived_and_nested_mut();
            project_nested_function_arguments(holder, nested);
        }
    }
}

/// What an output gives, as a wire out of it reads it ([`GraphSource::output_end`]).
struct OutputEnd<'a> {
    slot_type: SlotType,
    contract: Option<&'a OutputSlotContract>,
    /// What decides whether a wire reads its scene as a function, its output whole.
    passable: Option<&'a PassableScene<'a>>,
}

impl OutputEnd<'_> {
    /// The function its scene is passed as where `reader`, the input `label`, takes it
    /// (`slots::PassableScene::read_by`); `None` where a wire into it reads its value. Why the
    /// wire is refused, and what could be inserted on it, where `reader` takes a function it cannot be
    /// passed as.
    fn function_read_by(
        &self,
        reader: Option<&InputSlotContract>,
        label: &str,
    ) -> std::result::Result<Option<ReadAsFunction>, (Error, Vec<QuickFix>)> {
        let (Some(passable), Some(reader)) = (self.passable, reader) else {
            return Ok(None);
        };
        match passable.read_by(reader) {
            Ok(Ok(read)) => Ok(read),
            Ok(Err(refusal)) => Err((
                refusal_error(&self.slot_type, &reader.slot_type(), label, &refusal),
                refusal.fixes().to_vec(),
            )),
            Err(error) => Err((error, Vec::new())),
        }
    }

    /// The end a wire reads: `read`, the function [`Self::function_read_by`] reads it as, else its
    /// value.
    fn end<'a>(&'a self, read: Option<&'a ReadAsFunction>) -> PlugEnd<'a> {
        match read {
            Some(function) => function.plug_end(),
            None => PlugEnd::of_output(&self.slot_type, self.contract),
        }
    }
}

/// The inputs of each placement of `nested`, at any depth, taking the arguments of the function
/// the input it is nested in reads it as, of the placement whose pins `holder` reads
/// (`slots::PassableScene::read_by`): none where that input reads its value.
fn project_nested_function_arguments(
    holder: &Derived,
    nested: &mut BTreeMap<SlotId, NestedPlacement>,
) {
    for (input, nested) in nested.iter_mut() {
        let placement = &mut nested.placement;
        let arguments = nested_function_arguments(holder, input, placement);
        placement.values.derived.function_arguments = arguments;
        project_nested_function_arguments(&placement.values.derived, &mut placement.nested);
    }
}

/// The inputs of `placement`, nested in the input `input` of the placement whose pins `holder`
/// reads, taking the arguments of the function that input reads it as.
fn nested_function_arguments(
    holder: &Derived,
    input: &SlotId,
    placement: &Placement,
) -> BTreeSet<SlotId> {
    let reader = (holder.interface())
        .and_then(|interface| interface.input_contract_at(&SlotPath::of_slot(input.clone())));
    let (Some(reader), Some(interface)) = (reader, placement.values.derived.interface()) else {
        return BTreeSet::new();
    };
    let passable = PassableScene {
        interface,
        label: Cow::Borrowed(&placement.label),
        user_wires: &UserWires::default(),
    };
    match passable.read_by(reader) {
        Ok(Ok(Some(read))) => read.arguments.into_iter().collect(),
        Ok(Ok(None) | Err(_)) | Err(_) => BTreeSet::new(),
    }
}
