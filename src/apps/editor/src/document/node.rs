//! A UiNode the user placed - what kind it is, what they authored on it, and
//! its pins: those of the scene it places, or an Input's or Output's own -
//! and the pin ids and helpers the commands place UiNodes with.
//!
//! A *slot* is one of the scene's inputs or outputs; a *pin* is what the
//! canvas draws and wires: a slot, or a member of a Bundle slot the user
//! split, drawn under it (`PinAddress`).

use super::{AuthoredSceneSpec, DerivedEntries, DerivedPins, NodeId, SceneId};
use compiler::particles::ParticleFilter;
use coollab_formats::ui_graph;
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedAs, sort_in_interface_order};
pub use coollab_formats::{PlacedScene, StoredKind};
use coollab_scenes::{group_of, grouped_name};
use egui_noodle::{Graph, InPin, InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::Placed;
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

/// What a UiNode is, a placement holding the values set on its inputs.
pub type UiNodeKind = coollab_formats::UiNodeKind<PlacementValues>;

/// A scene placed by a UiNode, holding the values set on its inputs.
pub type Placement = coollab_formats::Placement<PlacementValues>;

/// What placed an owned UiNode ([`UiNode::owner`]), as the document stores it.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// The UiNode `node`, whose input `input` it feeds: the input's default function, or one
    /// the user picked or collapsed into it, alike, nested in its placement where it compiles
    /// (`scene_format::ScenePlacement::nested`). Never a wire of the user's: a wire reading its
    /// owner as a function takes the input as an argument, ignoring it.
    Input { node: NodeId, input: SlotId },
    /// As [`ui_graph::Owner::Scene`].
    Scene,
    /// As [`ui_graph::Owner::Wire`].
    Wire {
        node: NodeId,
        input: SlotId,
        hop: u8,
    },
}

impl Owner {
    /// The UiNode whose input it feeds, and that input; `None` for the scene's own, and for one a
    /// wire is routed through.
    pub fn fed(&self) -> Option<(NodeId, &SlotId)> {
        match self {
            Owner::Input { node, input } => Some((*node, input)),
            Owner::Scene | Owner::Wire { .. } => None,
        }
    }

    /// The UiNode its id is derived from: its owner, or the target of the wire owning it; `None`
    /// for the scene's own.
    pub fn node(&self) -> Option<NodeId> {
        match self {
            Owner::Input { node, .. } | Owner::Wire { node, .. } => Some(*node),
            Owner::Scene => None,
        }
    }

    /// The id of the UiNode placing `scene` it owns, were [`Self::node`] `node`; `None` for the
    /// scene's own, which is no derived id.
    pub fn derived_id(&self, node: NodeId, scene: SceneId) -> Option<NodeId> {
        match self {
            Owner::Input { input, .. } => Some(ui_graph::owned_id(node, input, scene)),
            Owner::Scene | Owner::Wire { .. } => self.of_a_ui_node()?.derived_id(node, scene),
        }
    }

    /// It, owning a UiNode where it compiles; `None` for one nested in an input.
    pub fn of_a_ui_node(&self) -> Option<ui_graph::Owner> {
        match self {
            Owner::Input { .. } => None,
            Owner::Scene => Some(ui_graph::Owner::Scene),
            Owner::Wire { node, input, hop } => Some(ui_graph::Owner::Wire {
                node: *node,
                input: input.clone(),
                hop: *hop,
            }),
        }
    }
}

impl From<ui_graph::Owner> for Owner {
    fn from(owner: ui_graph::Owner) -> Self {
        match owner {
            ui_graph::Owner::Scene => Owner::Scene,
            ui_graph::Owner::Wire { node, input, hop } => Owner::Wire { node, input, hop },
        }
    }
}

/// Where a placement is ([`Document::placement`](super::Document::placement)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlacementAt {
    /// Held by a UiNode on the canvas of the authored scene `scene`.
    OnCanvas { scene: SceneId },
    /// Nested in the input `input` of the placement `owner`, as the function placed there
    /// (`scene_format::ScenePlacement::nested`).
    Nested { owner: NodeId, input: SlotId },
}

/// A UiNode the user placed: what kind it is and what they authored on it. The document's record
/// of what `coollab_formats::ui_graph::UiNode` is to the graph format: the canvas's box around a
/// placement, or a UiNode intrinsic to its scene. Its slots, drawn as its pins, are derived beside
/// it ([`DerivedPins`]).
#[derive(Clone, Debug)]
pub struct UiNode {
    /// What it is: a placement is the one holder of what is set on it.
    pub(super) kind: UiNodeKind,
    /// The values set on a UiNode intrinsic to its scene, keyed by input: a Value's value and an
    /// Input's default, set on their input no wire feeds ([`own_value_input`]). A placement holds
    /// its own ([`PlacementValues`]).
    pub(super) own_values: BTreeMap<InputId, Value>,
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
    /// The input of another UiNode it feeds as the function placed there - its default, or a
    /// scene picked (`ui_graph::UiNode::owner`) -, which the canvas hides it inside; `None` for a
    /// UiNode the user placed. Recompiles when it changes.
    pub(super) owner: Option<Owner>,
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
    /// Auto unless a wire overrides it - see [`DerivedPins::inherited_inputs`] -
    /// or an implicit input, filled by its scene unless a wire feeds it - see
    /// [`DerivedPins::is_implicit_input`].
    Inherited,
}

/// What the user authored on a UiNode, as the document stores it: what [`UiNode::new`] takes.
pub struct AuthoredUiNode {
    pub kind: StoredKind,
    pub slot_values: BTreeMap<InputId, Value>,
    pub split_pins: BTreeSet<PinAddress>,
    pub tables: BTreeMap<SlotPath, AuthoredTable>,
    pub enabled: bool,
    pub filter: ParticleFilter<NodeId>,
    pub quality: QualityTrade,
    pub owner: Option<Owner>,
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
            owner: None,
            values_set_by_owner: BTreeMap::new(),
        }
    }

    /// The kind of the UiNode `id` it authors, labelled `label` where it places a scene, its
    /// placement holding the values set on it; and the values set on a UiNode intrinsic to its
    /// scene. Also its split pins, whether it is enabled, its filter and its owner.
    pub(super) fn into_kind(
        self,
        id: NodeId,
        label: String,
    ) -> (
        (UiNodeKind, BTreeMap<InputId, Value>),
        (
            BTreeSet<PinAddress>,
            bool,
            ParticleFilter<NodeId>,
            Option<Owner>,
        ),
    ) {
        let AuthoredUiNode {
            kind,
            slot_values,
            split_pins,
            tables,
            enabled,
            filter,
            quality,
            owner,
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
        let mut kind = kind.into_kind(id, label, values);
        if let Some(placement) = kind.placement_mut() {
            placement.quality = quality;
            placement.values_set_by_owner = values_set_by_owner;
        }
        ((kind, own_values), (split_pins, enabled, filter, owner))
    }
}

impl UiNode {
    /// The UiNode `id` as `authored` places it, and what the projection derives of it.
    /// `id` is what separates two placements of one scene: it keys the
    /// values of its unwired inputs.
    /// `placed_in` is what the scene it is placed in is: its kind, and
    /// for a particle scene, its dimension.
    pub fn new(
        entries: &DerivedEntries,
        authored: AuthoredUiNode,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) -> (Self, DerivedPins) {
        let ((kind, own_values), (split_pins, enabled, filter, owner)) =
            authored.into_kind(id, String::new());
        let mut node = Self {
            kind,
            own_values,
            split_pins,
            enabled,
            filter,
            owner,
        };
        let mut derived = DerivedPins::pending();
        node.refresh_from_entries(&mut derived, entries, id, placed_in);
        (node, derived)
    }

    /// Reads `derived`, what the projection derives of it, again from what `entries` now
    /// derives (`DerivedPins::refresh`), and its placement's label with it.
    pub(super) fn refresh_from_entries(
        &mut self,
        derived: &mut DerivedPins,
        entries: &DerivedEntries,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) {
        derived.refresh(entries, &self.kind, placed_in);
        let label = format!("{} #{id}", self.name_with(derived.interface(), entries));
        if let Some(placement) = self.kind.placement_mut() {
            placement.label = label;
        }
    }

    /// What the UiNode is called, its scene's interface being `interface`: its scene's or its
    /// rule's name, its group's first for a Blend or a Transition ("Blend (Multiply)"), the label
    /// of an Input, an Output or a Value, what an inherited input reads, a Math Expression's
    /// code, or "Audio Levels".
    pub fn name_with(&self, interface: Option<&Interface>, entries: &DerivedEntries) -> String {
        let name = (self.kind).name(|entry| entries.name(entry).unwrap_or("(missing)").to_owned());
        let placed_scene = self.kind.placement().is_some_and(|(placement, placed_as)| {
            matches!(placement.placed, Placed::Scene(_)) && placed_as != PlacedAs::Rule
        });
        match interface.and_then(group_of) {
            Some(group) if placed_scene => grouped_name(group, &name),
            Some(_) | None => name,
        }
    }

    /// What errors and profiles call it, the UiNode `id`: its placement's label, or its name and
    /// its id.
    pub fn label(&self, id: NodeId) -> Cow<'_, str> {
        match self.kind.placement() {
            Some((placement, _)) => Cow::Borrowed(&placement.label),
            None => Cow::Owned(format!(
                "{} #{id}",
                self.kind.name(|entry| entry.to_string())
            )),
        }
    }

    pub fn kind(&self) -> &UiNodeKind {
        &self.kind
    }

    /// The scene it places, with what is set on it; `None` for a UiNode intrinsic to its scene.
    pub fn placement(&self) -> Option<&Placement> {
        Some(self.kind.placement()?.0)
    }

    /// The value set on `input`; `None` when it is at its default.
    pub fn slot_value(&self, input: InputId) -> Option<&Value> {
        self.slot_values().get(&input)
    }

    /// The values set on its inputs: its placement's, or its own.
    pub fn slot_values(&self) -> &BTreeMap<InputId, Value> {
        match self.placement() {
            Some(placement) => &placement.values.slot_values,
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
            .map_or(&NONE, |placement| &placement.values.tables)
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

    /// The project's entries it places: see [`UiNodeKind::entries`].
    pub fn entries(&self) -> Vec<SceneId> {
        self.kind.entries()
    }

    /// The scene it places; `None` for a UiNode intrinsic to the scene.
    pub fn scene(&self) -> Option<SceneId> {
        self.kind.scene()
    }

    /// The input of another UiNode it feeds as the function placed there; `None` for a UiNode
    /// the user placed.
    pub fn owner(&self) -> Option<&Owner> {
        self.owner.as_ref()
    }

    /// The values its owner's default sets on its inputs.
    pub fn values_set_by_owner(&self) -> &BTreeMap<SlotId, serde_json::Value> {
        static NONE: BTreeMap<SlotId, serde_json::Value> = BTreeMap::new();
        self.placement()
            .map_or(&NONE, |placement| &placement.values_set_by_owner)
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
pub fn output_ui_nodes(graph: &Graph<UiNode, NodeId>) -> Vec<OutputUiNode> {
    let mut outputs: Vec<OutputUiNode> = graph
        .nodes()
        .filter_map(|(node, ui_node)| {
            let output = ui_node.payload.kind().as_output()?;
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
