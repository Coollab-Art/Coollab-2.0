//! What wiring an output into an input takes, as the compile will read it:
//! the input's type where its UiNode is placed with the wire
//! (`slots::Interface::placement`, which also answers an implicit map), then
//! `slots::plug` between the two pins. The one predicate the canvas asks
//! while a wire is dragged, `graph.connect` asks before wiring, and the
//! badge and the Inspector read a wire's conversion from.

use super::{Document, GraphSource, NodeId, input_id};
use egui_noodle::{InPin, OutPin, Wire};
use slots::{Conversion, Domain, Plug, PlugEnd, QuickFix, SlotType, plug};

/// What a wire from an output into an input takes.
#[derive(Clone, Debug, PartialEq)]
pub enum WirePlug {
    /// It plugs through `conversion`, each part at its default; nothing
    /// when the two types are the same.
    Allowed {
        conversion: Conversion,
        /// The domain of the input, its kind's if it declares none: what a
        /// domain fit fits into.
        target_domain: Option<Domain>,
    },
    /// The UiNode it feeds is applied to every row of what it carries (an
    /// implicit map).
    RowsRead,
    /// It does not plug: why, and the UiNodes that could bridge it.
    Refused {
        reason: String,
        fixes: Vec<QuickFix>,
    },
    /// One of its pins is not known yet: its scene is missing, or does not
    /// load. Nothing to refuse it on.
    Unknown,
}

impl WirePlug {
    /// Whether a wire may be drawn: allowed, or refused with a UiNode to
    /// bridge it, which the canvas offers on the drop.
    pub fn may_connect(&self) -> bool {
        match self {
            WirePlug::Allowed { .. } | WirePlug::RowsRead | WirePlug::Unknown => true,
            WirePlug::Refused { fixes, .. } => !fixes.is_empty(),
        }
    }

    /// The conversion the wire applies, with `stored` chosen on it - its
    /// default where `stored` is no longer offered - and whether it fell
    /// back so. `None` for a wire converting nothing a user chooses.
    pub fn applied(&self, stored: Option<&Conversion>) -> Option<(Conversion, bool)> {
        let WirePlug::Allowed {
            conversion,
            target_domain,
        } = self
        else {
            return None;
        };
        Some(conversion.stored_or_default(stored, target_domain.as_ref()))
    }
}

impl Document {
    /// What wiring `from` into `to` takes - the wire there or not.
    pub fn plug(&self, from: OutPin<NodeId>, to: InPin<NodeId>) -> WirePlug {
        if self.scene_of(from.node) != self.scene_of(to.node) {
            return WirePlug::Refused {
                reason: "the two nodes are in different scenes".to_owned(),
                fixes: Vec::new(),
            };
        }
        match self.graph_source_of(to.node) {
            Some(graph) => graph.plug(from, to),
            None => WirePlug::Unknown,
        }
    }

    /// What the wire `wire`, shown, takes; `None` once it is gone.
    pub fn wire_plug(&self, wire: Wire<NodeId>) -> Option<&WirePlug> {
        let graph = self.graph_source_of(wire.to.node)?;
        if !graph.graph.wires().contains(&wire) {
            return None;
        }
        graph.plugs.get(&wire.to)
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
    pub(super) fn plug(&self, from: OutPin<NodeId>, to: InPin<NodeId>) -> WirePlug {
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
        let (Some(output), Some(input)) = (
            producer.output_pin(from.output),
            consumer.input_pin(to.input),
        ) else {
            return WirePlug::Unknown;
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
                    reason: error.headline().to_owned(),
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
        let to_end = PlugEnd::of_input(&to_type, to_interface.input_contract_at(&input.path));
        let from_end = PlugEnd::of_output(
            &output.slot_type,
            from_interface.output_contract_at(&output.path),
        );
        match plug(from_end, to_end) {
            Plug::Allowed(conversion) => WirePlug::Allowed {
                conversion,
                target_domain: to_end.domain.copied().or_else(|| match &to_type {
                    SlotType::Simple(simple) => Domain::of_kind(simple.kind()),
                    SlotType::Bundle { .. } => None,
                }),
            },
            Plug::Refused(fixes) => WirePlug::Refused {
                reason: format!(
                    "a {} does not plug into \"{}\", which takes a {to_type}",
                    output.slot_type, input.label
                ),
                fixes,
            },
        }
    }

    /// What each wire shown takes, again: after the placements settle.
    pub(super) fn project_plugs(&mut self) {
        self.plugs = self
            .graph
            .wires()
            .iter()
            .map(|wire| (wire.to, self.plug(wire.from, wire.to)))
            .collect();
    }
}
