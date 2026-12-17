//! A UiNode the user placed - what kind it is, what they authored on it, and
//! its pins: those of the scene it places, or an Input's or Output's own -
//! and the pin ids and helpers the commands place UiNodes with.
//!
//! A *slot* is one of the scene's inputs or outputs; a *pin* is what the
//! canvas draws and wires: a slot, or a member of a Bundle slot the user
//! split, drawn under it (`PinAddress`).

use super::{Derived, DerivedEntries, GridCell, HolderId, NodeId, ProjectedNode, SceneId};
use compiler::particles::ParticleFilter;
pub use coollab_formats::StoredKind;
use coollab_formats::ui_graph::{self, HeldBy, WireInto};
use coollab_formats::{GRAPH_UI_NODE_PIN, HoldsPlaced, UiNodeKindOf, sort_in_interface_order};
use coollab_scenes::{group_of, grouped_name};
use egui_noodle::{Graph, InPin, InputId, OutputId};
use runtime::operations::prelude::DataType;
pub use scene_format::QualityTrade;
use slots::prelude::Value;
use slots::{ArchetypePart, InputSlot, Interface, Side, SlotId, SlotPath, SlotType};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use table::AuthoredTable;
use utils::{OptionExt, Result, ResultExt};

/// What the user set on the inputs of the scene a UiNode places, as the document holds it.
/// Beside what its kind compiles to: setting one never recompiles - but on a compile-time input
/// (`InputValues::compile_time_values`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlacementValues {
    /// The values set on its value inputs, keyed by input: where the user set one, and where
    /// placing an authored scene copied the default of each of its Inputs
    /// (`Document::defaults_copied_onto`), so a later change of that default leaves the UiNode as
    /// it was. The preview's value store is written from these, see
    /// `210-Authored and Live Values.md`. A value whose input is gone after a reload stays, like
    /// a wire into a missing input.
    pub slot_values: BTreeMap<InputId, Value>,
    /// The tables it holds for its Table inputs, read while nothing is wired into them (a
    /// Keyframes' keys), by input: one for each, from the moment it is placed
    /// (`Document::edits_holding_node_tables`). Editing one never recompiles, the executable
    /// reads it by its version (`TableAt::NodeInput`).
    pub tables: BTreeMap<SlotPath, AuthoredTable>,
}

/// What the projection holds of a placement: what the user set on its inputs, and what it derives
/// of it beside them. The values the document's placements set: each carries its own pins, nested
/// ones included.
#[derive(Clone, Debug)]
pub struct ProjectedValues {
    pub values: PlacementValues,
    pub derived: Derived,
}

impl ProjectedValues {
    /// `values`, nothing derived of them yet.
    pub(super) fn pending(values: PlacementValues) -> Self {
        Self {
            values,
            derived: Derived::pending(),
        }
    }
}

/// What a UiNode is, a placement holding the values set on its inputs and its pins.
pub type UiNodeKind = coollab_formats::UiNodeKind<ProjectedValues>;

/// A scene placed by a UiNode, or nested in an input of another placement, holding the values set
/// on its inputs and its pins.
pub type Placement = coollab_formats::Placement<ProjectedValues>;

/// A placement nested in an input of another, as the function placed there.
pub type NestedPlacement = coollab_formats::NestedUiPlacement<ProjectedValues>;

/// What holds a placement off its scene's canvas, as the clipboard carries it, beside its
/// holder, and as a document of format 14 or older stored it, a UiNode of its own. In memory, a
/// placement nested in an input is held by its holder ([`NestedPlacement`]), a renderer or a step
/// of a bridge by its graph (`GraphSource::held`).
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(from = "StoredOwner", into = "StoredOwner")]
pub enum Owner {
    /// The placement `node`, whose input `input` it feeds: the input's default function, or one
    /// the user picked or collapsed into it, alike, nested in it
    /// (`scene_format::ScenePlacement::nested`). Never a wire of the user's: a wire reading its
    /// holder as a function takes the input as an argument, ignoring it. A document of format 13
    /// or older stores it as a UiNode of its own, beside its holder, with a wire into its input.
    Input { node: NodeId, input: SlotId },
    /// Its graph, as its renderer, or a wire, as a step of its bridge.
    Held(HeldBy),
}

/// An [`Owner`] as it is written, in the shape 2.0.0-alpha.5 wrote: the renderer's holder as
/// `scene`, a bridge step's as `wire`.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredOwner {
    Input {
        node: NodeId,
        input: SlotId,
    },
    Scene,
    Wire {
        node: NodeId,
        input: SlotId,
        hop: u8,
    },
}

impl From<StoredOwner> for Owner {
    fn from(stored: StoredOwner) -> Self {
        match stored {
            StoredOwner::Input { node, input } => Owner::Input { node, input },
            StoredOwner::Scene => Owner::Held(HeldBy::Renderer),
            StoredOwner::Wire { node, input, hop } => Owner::Held(HeldBy::BridgeStep {
                wire: WireInto { node, input },
                hop,
            }),
        }
    }
}

impl From<Owner> for StoredOwner {
    fn from(owner: Owner) -> Self {
        match owner {
            Owner::Input { node, input } => StoredOwner::Input { node, input },
            Owner::Held(HeldBy::Renderer) => StoredOwner::Scene,
            Owner::Held(HeldBy::BridgeStep {
                wire: WireInto { node, input },
                hop,
            }) => StoredOwner::Wire { node, input, hop },
        }
    }
}

impl Owner {
    /// The placement whose input it feeds, and that input; `None` for a renderer or a step of a
    /// bridge.
    pub fn fed(&self) -> Option<(NodeId, &SlotId)> {
        match self {
            Owner::Input { node, input } => Some((*node, input)),
            Owner::Held(_) => None,
        }
    }

    /// The UiNode its id is derived from: its holder, or the target of the wire whose bridge it
    /// is a step of; `None` for the scene's renderer.
    pub fn node(&self) -> Option<NodeId> {
        match self {
            Owner::Input { node, .. }
            | Owner::Held(HeldBy::BridgeStep {
                wire: WireInto { node, .. },
                ..
            }) => Some(*node),
            Owner::Held(HeldBy::Renderer) => None,
        }
    }

    /// The id of the placement of `scene` it holds, were [`Self::node`] `node`; `None` for the
    /// scene's renderer, whose id derives from its scene ([`ui_graph::implicit_renderer_id`]).
    pub fn derived_id(&self, node: NodeId, scene: SceneId) -> Option<NodeId> {
        match self {
            Owner::Input { input, .. } => Some(super::owned_node_id(node, input, scene)),
            Owner::Held(HeldBy::BridgeStep {
                wire: WireInto { input, .. },
                hop,
            }) => Some(NodeId::placing(ui_graph::bridge_step_id(
                node, input, *hop, scene,
            ))),
            Owner::Held(HeldBy::Renderer) => None,
        }
    }
}

/// The pin the wire `wire` goes into, as the canvas keys it: a bridged wire's target is a whole
/// slot ([`super::GraphSource::wire_into`] names it back).
pub fn wire_pin(wire: &WireInto) -> InPin<NodeId> {
    InPin {
        node: wire.node,
        input: input_id(wire.input.as_str()),
    }
}

/// Where a placement is ([`Document::placement`](super::Document::placement)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlacementAt {
    /// Held by a UiNode on the canvas of the authored scene `scene`.
    OnCanvas { scene: SceneId },
    /// Nested in the input `input` of `owner` - a canvas UiNode, a Switcher's clip or layer, or a
    /// placement nested in turn - as the function placed there
    /// (`scene_format::ScenePlacement::nested`).
    Nested { owner: HolderId, input: SlotId },
    /// A clip, in the cell `cell` of the Switcher scene `scene`.
    InCell { scene: SceneId, cell: GridCell },
    /// Held off the canvas of the authored scene `scene`, by `held_by`.
    Held {
        scene: SceneId,
        held_by: HeldBy<InPin<NodeId>>,
    },
}

/// The way to a placement nested in an input: what holds it off any other - a canvas UiNode, a
/// Switcher's clip or layer -, then the input of each placement down to it, outermost first. What
/// [`Document::placement`](super::Document::placement) walks, from the id of the placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedPath {
    pub root: HolderId,
    pub inputs: Vec<SlotId>,
}

/// A UiNode the user placed: what kind it is and what they authored on it. The document's record
/// of what `coollab_formats::ui_graph::UiNode` is to the graph format: the canvas's box around a
/// placement, or a UiNode intrinsic to its scene. A placement holds its pins beside what is set on
/// it ([`ProjectedValues`]), and the placements nested in its inputs; a UiNode intrinsic to its
/// scene's pins are its canvas UiNode's ([`ProjectedNode`]).
#[derive(Clone, Debug)]
pub struct UiNode {
    /// What it is: a placement is the one holder of what is set on it.
    pub(super) kind: UiNodeKind,
    /// The values set on a UiNode intrinsic to its scene, keyed by input: a Value's value and an
    /// Input's default, set on their input no wire feeds ([`own_value_input`]). A placement holds
    /// its own ([`PlacementValues`]).
    pub(super) own_values: BTreeMap<InputId, Value>,
    /// What is nested in the inputs of a UiNode intrinsic to its scene: an Input of an image's
    /// function standing in for its input ([`coollab_formats::default_function_input`]). A
    /// placement holds its own ([`scene_format::ScenePlacement::nested`]).
    pub(super) own_nested: BTreeMap<SlotId, NestedPlacement>,
    /// The Bundle pins the user split, each drawn with its members' pins
    /// under it. Beside `kind`, in a map of its own in the document, so
    /// two people splitting two pins both keep theirs. A split whose pin is
    /// gone after a reload stays, like a wire into a missing input.
    pub(super) split_pins: BTreeSet<PinAddress>,
    /// Whether it takes part in its scene: a disabled rule or Table of
    /// particles is left out of its particle system, kept with its wiring
    /// and shown disabled. Beside `kind`, since it is meant for every UiNode, which
    /// a graph scene will bypass. Recompiles when it changes.
    pub(super) enabled: bool,
    /// Which particles a rule's stages run on, or a renderer draws: every
    /// particle for any other UiNode. Beside `kind`, like `enabled`.
    /// Recompiles when it changes.
    pub(super) filter: ParticleFilter<NodeId>,
}

/// Which pin of a UiNode: its side and its path. In `UiNode::split_pins`,
/// a Bundle pin split into its members' pins, drawn under it. A split input
/// takes each member from the wire into that member's pin, the others from
/// the wire into its own pin, its *rest*; a split output still gives the
/// whole Bundle from its own pin. A member that is a Bundle splits again.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct PinAddress {
    pub side: Side,
    /// `transform`, or a member of it: `transform.position`.
    #[schemars(with = "String")]
    pub path: SlotPath,
}

impl PinAddress {
    /// What the document keys it by: `input:transform.position`.
    pub fn key(&self) -> String {
        format!("{}:{}", self.side, self.path)
    }

    /// What [`Self::key`] wrote.
    pub fn from_key(key: &str) -> Result<Self> {
        let (side, path) = key
            .split_once(':')
            .internal_context("a split pin in the document is not keyed by its side")?;
        let side = side
            .parse::<Side>()
            .with_internal_context(|| format!("'{side}' is no side of a node"))?;
        Ok(Self {
            side,
            path: SlotPath::parse(path)?,
        })
    }
}

/// A pin the canvas draws: one of its scene's slots, or a member of one the
/// user split, at any depth, drawn under it. `Id` is its side's id,
/// `InputId` or `OutputId`, so an input pin has no output id to mistake.
#[derive(Clone, Debug)]
pub struct Pin<Id> {
    /// The hash of `path` ([`input_id`], [`output_id`]).
    pub id: Id,
    pub path: SlotPath,
    pub slot_type: SlotType,
    /// What names it in words - a refused wire's error: the slot's label, then the members
    /// leading to it, `Transform.position` (`InputSlot::label`).
    pub label: String,
    /// What the canvas prints beside it, as `label` but from the slot's pin label: none for a
    /// scene's one main input or output declaring no label (`InputSlot::pin_label`).
    pub canvas_label: Option<String>,
    pub kind: PinKind,
    /// The archetype part its slot plays, which draws it as an arrow.
    pub archetype_part: Option<ArchetypePart>,
}

/// What a pin draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinKind {
    /// A slot, or a member of a split one.
    Plain,
    /// A Bundle slot drawn with its members' pins under it - see
    /// [`PinAddress`].
    Split,
    /// A slot the scene placing it feeds: one playing an inherited role, on
    /// Auto unless a wire overrides it - see [`Derived::inherited_inputs`](super::Derived::inherited_inputs) -
    /// or an implicit input, filled by its scene unless a wire feeds it - see
    /// [`Derived::is_implicit_input`](super::Derived::is_implicit_input).
    Inherited,
}

/// What the user authored on a UiNode, as the document stores it: what [`Self::into_ui_node`] makes a UiNode of.
pub struct AuthoredUiNode {
    pub kind: StoredKind,
    pub slot_values: BTreeMap<InputId, Value>,
    pub split_pins: BTreeSet<PinAddress>,
    pub tables: BTreeMap<SlotPath, AuthoredTable>,
    pub enabled: bool,
    pub filter: ParticleFilter<NodeId>,
    pub quality: QualityTrade,
    pub values_set_by_owner: BTreeMap<SlotId, serde_json::Value>,
}

impl AuthoredUiNode {
    /// A UiNode of `kind` as it is placed: nothing set on it, enabled, running on every particle,
    /// owned by none.
    pub fn placing(kind: StoredKind) -> Self {
        Self {
            kind,
            slot_values: BTreeMap::new(),
            split_pins: BTreeSet::new(),
            tables: BTreeMap::new(),
            enabled: true,
            filter: ParticleFilter::default(),
            quality: QualityTrade::default(),
            values_set_by_owner: BTreeMap::new(),
        }
    }

    /// The UiNode `id` it authors, labelled `label` where it places a scene: its placement
    /// holding the values set on it, or the values set on a UiNode intrinsic to its scene its own.
    /// Nothing nested in it, nothing derived of it yet.
    pub(super) fn into_ui_node(self, id: NodeId, label: String) -> UiNode {
        let AuthoredUiNode {
            kind,
            slot_values,
            split_pins,
            tables,
            enabled,
            filter,
            quality,
            values_set_by_owner,
        } = self;
        let places_a_scene = kind.intrinsic::<PlacementValues>().is_none();
        let (values, own_values) = if places_a_scene {
            (
                PlacementValues {
                    slot_values,
                    tables,
                },
                BTreeMap::new(),
            )
        } else {
            (PlacementValues::default(), slot_values)
        };
        let mut kind = kind.into_kind(
            id.of_its_placement(),
            label,
            ProjectedValues::pending(values),
        );
        if let Some(placement) = kind.placement_mut() {
            placement.quality = quality;
            placement.values_set_by_owner = values_set_by_owner;
        }
        UiNode {
            kind,
            own_values,
            own_nested: BTreeMap::new(),
            split_pins,
            enabled,
            filter,
        }
    }
}

impl UiNode {
    /// What the UiNode is called, its scene's interface being `interface`: its scene's or its
    /// rule's name, its group's first for a Blend or a Transition ("Blend (Multiply)"), the label
    /// of an Input, an Output or a Value, what an inherited input reads, a Math Expression's
    /// code, or "Audio Levels".
    pub fn name_with(&self, interface: Option<&Interface>, entries: &DerivedEntries) -> String {
        name_of_kind(&self.kind, interface, entries)
    }

    /// What errors and profiles call it, the UiNode `id`: its placement's label, or its name and
    /// its id.
    pub fn label(&self, id: NodeId) -> Cow<'_, str> {
        self.kind.label(id)
    }

    pub fn kind(&self) -> &UiNodeKind {
        &self.kind
    }

    /// The scene it places, with what is set on it; `None` for a UiNode intrinsic to its scene.
    pub fn placement(&self) -> Option<&Placement> {
        self.kind.placement()
    }

    /// The value set on `input`; `None` when it is at its default.
    pub fn slot_value(&self, input: InputId) -> Option<&Value> {
        self.slot_values().get(&input)
    }

    /// The values set on its inputs: its placement's, or its own.
    pub fn slot_values(&self) -> &BTreeMap<InputId, Value> {
        match self.placement() {
            Some(placement) => &placement.values.values.slot_values,
            None => &self.own_values,
        }
    }

    pub fn split_pins(&self) -> &BTreeSet<PinAddress> {
        &self.split_pins
    }

    /// The tables it holds for its unwired Table inputs, by input.
    pub fn tables(&self) -> &BTreeMap<SlotPath, AuthoredTable> {
        static NONE: BTreeMap<SlotPath, AuthoredTable> = BTreeMap::new();
        self.placement()
            .map_or(&NONE, |placement| &placement.values.values.tables)
    }

    /// The placements nested in its inputs, by input: its placement's, or an Input of an image's.
    pub fn nested(&self) -> &BTreeMap<SlotId, NestedPlacement> {
        match self.placement() {
            Some(placement) => &placement.nested,
            None => &self.own_nested,
        }
    }

    /// As [`Self::nested`], to edit.
    pub(super) fn nested_mut(&mut self) -> &mut BTreeMap<SlotId, NestedPlacement> {
        match self.kind.placement_mut() {
            Some(placement) => &mut placement.nested,
            None => &mut self.own_nested,
        }
    }

    /// Every placement nested in it, at any depth, each before those nested in it.
    pub fn nested_placements(&self) -> impl Iterator<Item = &Placement> {
        (self.nested().values()).flat_map(|nested| nested.placement.placements())
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn filter(&self) -> &ParticleFilter<NodeId> {
        &self.filter
    }

    /// Its placement's trade of quality for speed; the default for a UiNode intrinsic to its
    /// scene.
    pub fn quality(&self) -> QualityTrade {
        self.placement()
            .map_or_else(QualityTrade::default, |placement| placement.quality)
    }

    /// The project's entry it places: see [`UiNodeKind::placed_entry`].
    pub fn placed_entry(&self) -> Option<SceneId> {
        self.kind.placed_entry()
    }

    /// The project's scene it places, as a scene or a pack: see [`UiNodeKind::scene`].
    pub fn scene(&self) -> Option<SceneId> {
        self.kind.scene()
    }

    /// The values its owner's default sets on its inputs.
    pub fn values_set_by_owner(&self) -> &BTreeMap<SlotId, serde_json::Value> {
        static NONE: BTreeMap<SlotId, serde_json::Value> = BTreeMap::new();
        self.placement()
            .map_or(&NONE, |placement| &placement.values_set_by_owner)
    }
}

/// What a UiNode or a placement of `kind` is called, its scene's interface being `interface`: see
/// [`UiNode::name_with`].
pub(super) fn name_of_kind<P: HoldsPlaced>(
    kind: &UiNodeKindOf<P>,
    interface: Option<&Interface>,
    entries: &DerivedEntries,
) -> String {
    let name = kind.name(|entry| entries.name(entry).unwrap_or("(missing)").to_owned());
    let placed_scene = kind.scene().is_some();
    match interface.and_then(group_of) {
        Some(group) if placed_scene => grouped_name(group, &name),
        Some(_) | None => name,
    }
}

/// A pin is identified by nothing but its name, so its id is a stable hash of
/// that: reordering a shader's inputs moves no wires, and the hash is FNV-1a,
/// so it is the same across Rust versions and across a save and a load.
/// Renaming a pin does break its wires - there is no information to do
/// better with. See `176-ISF Pin Identity.md`.
pub fn input_id(name: &str) -> InputId {
    InputId(utils::stable_hash(name))
}

/// The input holding a Value's value or an Input's default
/// ([`coollab_formats::VALUE_INPUT`]).
pub fn own_value_input() -> InputId {
    input_id(coollab_formats::VALUE_INPUT)
}

/// An output pin's id, by the same rule as [`input_id`].
pub fn output_id(name: &str) -> OutputId {
    OutputId(utils::stable_hash(name))
}

/// The one pin of an Output UiNode of a graph scene, its input.
pub fn output_ui_node_pin(node: NodeId) -> InPin<NodeId> {
    InPin {
        node,
        input: input_id(GRAPH_UI_NODE_PIN),
    }
}

/// An Output UiNode of a scene: the output it declares, and its label.
pub struct OutputUiNode {
    pub node: NodeId,
    pub id: SlotId,
    pub label: String,
}

/// The Output UiNodes of `graph`, in the order the scene's interface lists
/// its outputs.
pub fn output_ui_nodes(graph: &Graph<ProjectedNode, NodeId>) -> Vec<OutputUiNode> {
    let mut outputs: Vec<OutputUiNode> = graph
        .nodes()
        .filter_map(|(node, ui_node)| {
            let output = ui_node.payload.node.kind().as_output()?;
            Some(OutputUiNode {
                node,
                id: output.id.clone(),
                label: output.label.clone(),
            })
        })
        .collect();
    sort_in_interface_order(&mut outputs, |output| {
        (Cow::Borrowed(&output.label), &output.id)
    });
    outputs
}

/// Whether `value` is exactly of the type `slot` holds a value set on it in
/// ([`DataType::holds`], `slots::InputSlotContract::held_value_type`): its 3D
/// form for an input following the dimension.
pub fn slot_takes(slot: &InputSlot, value: &Value) -> bool {
    DataType::Slot(slot.contract.held_value_type()).holds(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owner_reads_and_writes_the_shape_older_builds_stored() {
        let node = NodeId::new(1, 2);
        let input = SlotId::new("shape").unwrap();
        let owners = [
            Owner::Input {
                node,
                input: input.clone(),
            },
            Owner::Held(HeldBy::Renderer),
            Owner::Held(HeldBy::BridgeStep {
                wire: WireInto { node, input },
                hop: 1,
            }),
        ];
        let stored = owners
            .each_ref()
            .map(|owner| serde_json::to_value(owner).unwrap());
        assert!(stored[0].get("input").is_some());
        assert_eq!(stored[1], serde_json::json!("scene"));
        assert!(stored[2].get("wire").is_some());
        for (owner, stored) in owners.iter().zip(stored) {
            assert_eq!(&serde_json::from_value::<Owner>(stored).unwrap(), owner);
        }
    }
}
