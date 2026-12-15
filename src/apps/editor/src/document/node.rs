//! A UiNode the user placed - what kind it is, what they authored on it, and
//! its pins: those of the scene it places, or an Input's or Output's own -
//! and the pin ids and helpers the commands place UiNodes with.
//!
//! A *slot* is one of the scene's inputs or outputs; a *pin* is what the
//! canvas draws and wires: a slot, or a member of a Bundle slot the user
//! split, drawn under it (`PinAddress`).

use super::{AuthoredSceneSpec, DerivedEntries, NodeId, SceneId};
use compiler::particles::{ParticleFilter, drive_toggle_id};
use coollab_formats::ui_graph::{self, ParticleRole};
use coollab_formats::{
    AuthoredSceneKind, GRAPH_UI_NODE_PIN, PinsFrom, PlacedAs, picker_defaults_arriving,
    sort_in_interface_order,
};
pub use coollab_formats::{PlacedScene, StoredKind};
use coollab_scenes::{group_of, grouped_name};
use egui_noodle::{Graph, InPin, InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::InterfaceState;
use scene_format::Placed;
pub use scene_format::QualityTrade;
use slots::prelude::{BoolValue, Value};
use slots::{
    ArchetypePart, Arriving, Binding, BoundTypes, CodeEncoding, Dimension, ElementRole, InputSlot,
    Interface, OutputSlot, Role, Side, SlotId, SlotPath, SlotType, UsersWires,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use strum::IntoEnumIterator;
use table::AuthoredTable;
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// What the user set on the inputs of the scene a UiNode places, as the document holds it.
/// Beside what its kind compiles to: setting one never recompiles - but on a compile-time input
/// ([`UiNode::compile_time_values`]).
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

/// A UiNode the user placed: what kind it is and what they authored on it,
/// and its slots, drawn as its pins. The document's record of what
/// `coollab_formats::ui_graph::UiNode` is to the graph format: the canvas's box around a
/// placement, or a UiNode intrinsic to its scene.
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
    /// The slots of the scene it places, of the rule it places, or an
    /// Input's or Output's own (`UiNodeKind::own_interface`). Derived, never
    /// edited: taken from the same `Scene` compilation places - the
    /// same reflection of a rule its particle scene compiles - so the pins
    /// drawn and the pins compiled cannot disagree. Not ready while a task
    /// reflects its rule, or when it fails, which callers must read as
    /// "nothing known" rather than "this UiNode takes nothing". See
    /// `181-Pins Belong to the Node.md`.
    pub(super) interface: InterfaceState,
    /// The dimension a Rule UiNode's placement binds its pins following the dimension to: its
    /// particle scene's. `None` for any other, bound to what is wired into it. Set with
    /// `interface`.
    pub(super) placed_in_dimension: Option<Dimension>,
    /// The kind of the scene it is placed in. Set with `interface`.
    pub(super) placed_in_kind: AuthoredSceneKind,
    /// What its scene's interface is where it is placed, from the types
    /// wired into it (`Interface::binding`, which the compile places it
    /// by): its generic inputs bound, and the type of each of its outputs.
    /// Its pins show it. Unbound, its pins showing the types they declare,
    /// while it does not place.
    /// Derived by the projection, from the wires shown. Set with [`Self::set_binding`].
    binding: Binding,
    /// What arrives from the function each of its scene's pickers of a single value places while
    /// nothing is wired into it (`coollab_formats::picker_defaults_arriving`, which the compile places
    /// it with): what its placement binds such an input to, unwired. Set with `interface`.
    pub(super) picker_defaults: BTreeMap<SlotId, Arriving>,
    /// What it is to the system of the particle scene it is placed in: a
    /// pack's pins are a rule's (`coollab_formats::ParticleScene::pack_pins`),
    /// a renderer's particles an input its scene feeds while no wire does
    /// ([`Self::is_implicit_input`]); `Ordinary` in a graph scene. Set with
    /// `interface`.
    pub(super) particle_role: ParticleRole,
    /// Its inputs taking the arguments of the function every wire out of it reads it as
    /// (`slots::Interface::read_as_function_by`): none where one reads its value, which reads
    /// them as they are. Derived by the projection, with what each wire takes.
    pub(super) function_arguments: BTreeSet<SlotId>,
    /// What the user wired into each of its inputs, by its type: never what it owns, a default or
    /// a pick, which an argument replaces. What decides whether a wire out of it reads it as a
    /// function (`slots::PassableScene`). Derived by the projection.
    pub(super) users_wires: UsersWires,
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

/// A slot [`UiNode::pins_of`] draws pins for, the slot and its members when it is split.
struct SlotPin<'a> {
    id: &'a SlotId,
    label: String,
    canvas_label: Option<String>,
    slot_type: SlotType,
    archetype_part: Option<ArchetypePart>,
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
    /// Auto unless a wire overrides it - see [`UiNode::inherited_inputs`] -
    /// or an implicit input, filled by its scene unless a wire feeds it - see
    /// [`UiNode::is_implicit_input`].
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
    /// `id` is what separates two placements of one scene: it keys the
    /// values of its unwired inputs.
    /// `placed_in` is what the scene it is placed in is: its kind, and
    /// for a particle scene, its dimension.
    pub fn new(
        entries: &DerivedEntries,
        authored: AuthoredUiNode,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) -> Self {
        let ((kind, own_values), (split_pins, enabled, filter, owner)) =
            authored.into_kind(id, String::new());
        let mut node = Self {
            kind,
            own_values,
            split_pins,
            enabled,
            filter,
            owner,
            // Read just below.
            interface: InterfaceState::Pending,
            placed_in_dimension: None,
            placed_in_kind: AuthoredSceneKind::Graph,
            binding: Binding::default(),
            picker_defaults: BTreeMap::new(),
            particle_role: ParticleRole::Ordinary,
            function_arguments: BTreeSet::new(),
            users_wires: UsersWires::default(),
        };
        node.refresh_from_entries(entries, id, placed_in);
        node
    }

    /// Reads its interface and its placement's label again, from the scene or the
    /// rule it places as `entries` now derives it, or from its own kind, and
    /// what of it a scene such as `placed_in` feeds itself. An Input or
    /// Output whose pins cannot be drawn (a Bundle) fails, saying why.
    pub(super) fn refresh_from_entries(
        &mut self,
        entries: &DerivedEntries,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) {
        let label = self.label_in(entries, id);
        if let Some(placement) = self.kind.placement_mut() {
            placement.label = label;
        }
        let role = match placed_in.kind() {
            AuthoredSceneKind::Particles => entries.particle_role(&self.kind),
            AuthoredSceneKind::Graph => ParticleRole::Ordinary,
        };
        let placed_in_dimension = match (self.kind.placement(), placed_in) {
            (Some((_, PlacedAs::Rule)), AuthoredSceneSpec::Particles(settings)) => {
                Some(settings.dimension)
            }
            _ => None,
        };
        self.interface = match (&role, self.kind.pins_from()) {
            // A pack's pins are a rule's, not its scene's: failing when its scene's Inputs collide
            // with them.
            (ParticleRole::Pack(scene), _) => scene.pack_pins().cloned().into(),
            (_, PinsFrom::Scene(scene)) => match entries.scenes.get(scene) {
                // While pending, its last interface: its pins do not flicker.
                Ok(scene) => scene.latest_interface().cloned(),
                // Two sessions merged: one removed the scene the other placed.
                Err(_) => InterfaceState::Failed(
                    user_error!("the scene it places is no longer in the project")
                        .fix("delete the node"),
                ),
            },
            (_, PinsFrom::Rule(rule)) => rule_interface(entries, rule, placed_in_dimension),
            (_, PinsFrom::Own(own)) => own.map(Arc::new).into(),
        };
        self.placed_in_dimension = placed_in_dimension;
        self.placed_in_kind = placed_in.kind();
        self.particle_role = role.without_scene();
        self.refresh_picker_defaults(entries);
        let binding = match self.interface.ready() {
            // Unbound but for its dimension until the projection binds it.
            Some(interface) => interface
                .binding(placed_in_dimension, |_| None)
                .unwrap_or_else(|_| interface.unbound_binding()),
            None => Binding::default(),
        };
        self.set_binding(binding);
    }

    /// Binds its scene as `binding` says. Returns whether its binding changed.
    pub(super) fn set_binding(&mut self, binding: Binding) -> bool {
        let changed = self.binding != binding;
        self.binding = binding;
        changed
    }

    /// Where its scene is placed, from the types wired into it ([`Self::set_binding`]).
    #[cfg(test)]
    pub(super) fn binding(&self) -> &Binding {
        &self.binding
    }

    /// The dimension its placement binds: what its inputs show and start at
    /// (`InputSlot::fields`).
    pub fn dimension(&self) -> Dimension {
        self.binding.bound_types.dimension()
    }

    /// Reads again what its pickers place while nothing is wired into them, as `entries`
    /// now derives the scenes: their defaults.
    fn refresh_picker_defaults(&mut self, entries: &DerivedEntries) {
        self.picker_defaults = match self.kind.scene() {
            Some(scene) if self.interface().is_some() => {
                picker_defaults_arriving(&entries.scenes, &scene, &mut Vec::new())
                    // A default missing or not loading places none: its pins show the types its
                    // scene declares, and the compile of this UiNode reports the same error.
                    .unwrap_or_else(|_| BTreeMap::new())
            }
            _ => BTreeMap::new(),
        };
    }

    /// Whether its input `slot` is fed by the scene it is placed in while no
    /// wire feeds it: a renderer's particles, in a particle scene. Drawn as an
    /// inherited input is; a wire into it makes the UiNode an ordinary one,
    /// drawing what is wired.
    pub fn is_implicit_input(&self, slot: &SlotId) -> bool {
        matches!(&self.particle_role, ParticleRole::Renderer { particles } if particles == slot)
    }

    pub fn particle_role(&self) -> &ParticleRole {
        &self.particle_role
    }

    /// What the UiNode is called: its scene's or its rule's name, its group's first for a Blend or
    /// a Transition ("Blend (Multiply)"), the label of an Input, an Output or a Value, what an
    /// inherited input reads, a Math Expression's code, or "Audio Levels".
    pub fn name(&self, entries: &DerivedEntries) -> String {
        let name = (self.kind).name(|entry| entries.name(entry).unwrap_or("(missing)").to_owned());
        let placed_scene = self.kind.placement().is_some_and(|(placement, placed_as)| {
            matches!(placement.placed, Placed::Scene(_)) && placed_as != PlacedAs::Rule
        });
        match self.interface().and_then(group_of) {
            Some(group) if placed_scene => grouped_name(group, &name),
            Some(_) | None => name,
        }
    }

    /// What errors and profiles call the UiNode `id`, as `entries` names what it places: its name
    /// and its id.
    fn label_in(&self, entries: &DerivedEntries, id: NodeId) -> String {
        format!("{} #{}", self.name(entries), id)
    }

    /// The interface of the scene it places, or its own, in both dimensions: its slots' fields
    /// are read in [`Self::dimension`]. `None` while it is not ready.
    pub fn interface(&self) -> Option<&Interface> {
        self.interface.ready().map(Arc::as_ref)
    }

    pub fn interface_state(&self) -> &InterfaceState {
        &self.interface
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

    /// Whether it holds a filter it may not (`ParticleRole::may_hold_a_filter`): a rule become a
    /// spawner, a UiNode pasted or merged where it takes none.
    pub fn holds_a_filter_it_does_not_take(&self) -> bool {
        !self.filter.lets_every_particle_pass() && !self.particle_role.may_hold_a_filter()
    }

    /// Whether it may be disabled: a rule, a Table of particles - a
    /// population or a spawner - or a pack, for now.
    pub fn may_be_disabled(&self) -> bool {
        self.particle_role.is_system_part()
    }

    /// The values its compile-time inputs take where one is set on them
    /// (a rule's `drive_<role>` toggles), by slot: what the compile reads
    /// of its slot values. One whose input is gone, or no longer fits, is left
    /// out: the compile takes the default, as the input does.
    pub fn compile_time_values(&self) -> BTreeMap<SlotId, Value> {
        self.compile_time_values_of(self.slot_values())
    }

    /// [`Self::compile_time_values`] as they would be with `slot_values` set
    /// on its inputs.
    pub(super) fn compile_time_values_of(
        &self,
        slot_values: &BTreeMap<InputId, Value>,
    ) -> BTreeMap<SlotId, Value> {
        (self.scene_inputs())
            .filter(|slot| slot.contract.compile_time)
            .filter_map(|slot| {
                let value = slot_values.get(&input_id(slot.contract.id.as_str()))?;
                slot_takes(slot, value).then(|| (slot.contract.id.clone(), value.clone()))
            })
            .collect()
    }

    /// A rule's or a pack's `drive_<role>` toggles: each attribute it can
    /// drive, the input turning it on, and whether it is on; none for any other
    /// UiNode.
    pub fn drive_toggles(&self) -> Vec<(ElementRole, SlotId, bool)> {
        if !self.particle_role.has_drive_toggles() {
            return Vec::new();
        }
        ElementRole::iter()
            .filter_map(|role| {
                let id = drive_toggle_id(role);
                let slot = self.scene_inputs().find(|slot| slot.contract.id == id)?;
                let Value::Bool(BoolValue(on)) = *self.slot_value_or_default(slot)?.0 else {
                    return None;
                };
                Some((role, id, on))
            })
            .collect()
    }

    /// The roles the system of the particle scene it places drives, for a
    /// UiNode placing one as a system of its own, not a pack, in a particle
    /// scene: set inside that scene, not here. None for any other UiNode -
    /// a graph scene's never shows what particles drive -, or a particle
    /// scene that does not load.
    pub fn roles_driven_inside<'a>(&self, entries: &'a DerivedEntries) -> &'a [ElementRole] {
        let (ParticleRole::Ordinary, AuthoredSceneKind::Particles) =
            (&self.particle_role, self.placed_in_kind)
        else {
            return &[];
        };
        (self.scene())
            .and_then(|scene| entries.particle_scenes.get(&scene))
            .map_or(&[], |particles| particles.driven_roles())
    }

    /// The value set on `slot`, when it is of the type the input takes now -
    /// inside its domain or not.
    pub fn slot_value_as_set<'a>(&'a self, slot: &InputSlot) -> Option<&'a Value> {
        (self.slot_value(input_id(slot.contract.id.as_str())))
            .filter(|value| slot_takes(slot, value))
    }

    /// The value `slot` takes: the one set on it, else the one its owner's default function sets
    /// on it, else its default; `None` for an input only a wire feeds. A value that no longer fits the input comes
    /// back with the error saying why: of another type (its shader changed
    /// the input's type since it was set), the input takes its default; outside
    /// the input's domain (a scene update narrowed it), it is brought into it.
    pub fn slot_value_or_default<'a>(
        &'a self,
        slot: &'a InputSlot,
    ) -> Option<(Cow<'a, Value>, Option<Error>)> {
        let dimension = self.dimension();
        let default = slot.fields(dimension).default.as_ref()?;
        Some(match self.slot_value(input_id(slot.contract.id.as_str())) {
            // What its owner's default declares, read as the scene's default is - one that no
            // longer reads leaves the scene's, and says so.
            None => match self.values_set_by_owner().get(&slot.contract.id) {
                None => (Cow::Borrowed(default), None),
                Some(written) => match slot.value_from_written(written) {
                    Ok(declared) => (Cow::Owned(declared), None),
                    Err(error) => {
                        let misfit = error.context(format!(
                            "the value its default function sets on input \"{}\" no longer fits it",
                            slot.label(dimension)
                        ));
                        (Cow::Borrowed(default), Some(misfit))
                    }
                },
            },
            Some(value) if !slot_takes(slot, value) => {
                let of_another_type = user_error!(
                    "the value set on input \"{}\" is a {}, but the input now takes a {}",
                    slot.label(dimension),
                    DataType::of_value(value),
                    slot.contract.slot_type()
                )
                .fix("set the value again, or reset it to its default");
                (Cow::Borrowed(default), Some(of_another_type))
            }
            Some(value) => match slot.fitted_if_outside(value, dimension) {
                Ok(None) => (Cow::Borrowed(value), None),
                Ok(Some(fitted)) => {
                    let outside = user_error!(
                        "the value set on input \"{}\" is outside what it accepts now: it is brought into it",
                        slot.label(dimension)
                    )
                    .fix("set the value again, or reset it to its default");
                    (Cow::Owned(fitted), Some(outside))
                }
                // A domain holding no value of its ValueType: its scene is refused
                // when read (`Interface::verify_values`), so never here.
                Err(error) => (Cow::Borrowed(default), Some(error)),
            },
        })
    }

    /// A Value's value or an Input's default: [`Self::unwired_value`] of its
    /// own input ([`own_value_input`]).
    pub fn own_value(&self) -> Option<(Cow<'_, Value>, Option<Error>)> {
        self.unwired_value(&SlotPath::of_slot(coollab_formats::value_input_id()))
    }

    /// What the compiled graph reads for its input `slot` while nothing is
    /// wired into it - the value set on it, or its default - a Value's value
    /// and an Input's default among them; and why a value set no longer
    /// fits, when it does not. `None` where nothing is set: an input only a
    /// wire can feed, a member of a split input.
    pub fn unwired_value(&self, slot: &SlotPath) -> Option<(Cow<'_, Value>, Option<Error>)> {
        // TODO(Slots) the editor sets no value on a member's pin yet.
        if !slot.member.is_root() {
            return None;
        }
        let input = self.scene_input(input_id(slot.slot.as_str()))?;
        let (held, misfit) = self.slot_value_or_default(input)?;
        Some(match self.value_in_bound_dimension(input, &held) {
            Ok(Some(projected)) => (Cow::Owned(projected), misfit),
            Ok(None) => (held, misfit),
            Err(error) => (held, Some(error)),
        })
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

    /// Whether its scene's input `id` is an argument of the function every wire out of it passes
    /// it as, which that function takes in place of its value or default.
    pub fn is_function_argument(&self, id: &SlotId) -> bool {
        self.function_arguments.contains(id)
    }

    /// Its scene's inputs calling a scene on each row; none while it is not ready.
    pub fn inputs_called_on_rows(&self) -> impl Iterator<Item = &InputSlot> {
        (self.scene_inputs()).filter(|slot| slot.contract.is_called_on_rows())
    }

    /// The types its scene's generic inputs are bound to: what a scene
    /// picked for a function input is checked against.
    pub fn bound_types(&self) -> &BoundTypes {
        &self.binding.bound_types
    }

    /// The dimension a Rule UiNode's placement binds its pins to: its particle scene's. `None`
    /// for any other UiNode.
    pub fn placed_in_dimension(&self) -> Option<Dimension> {
        self.placed_in_dimension
    }

    /// The type its input `slot` shows, which a value set on it is given in: the type its
    /// placement binds it to, its declared one for a generic input no placement binds yet.
    pub fn shown_type(&self, slot: &InputSlot) -> SlotType {
        (slot.contract.bound_type_if_bound(self.bound_types()))
            .unwrap_or_else(|| slot.contract.slot_type())
    }

    /// `held`, a value set on its input `slot` or its default, as its placement reads it - its
    /// 3D form projected into its placement's dimension for one following the dimension; `None`
    /// where it reads it as held.
    pub fn value_in_bound_dimension(
        &self,
        slot: &InputSlot,
        held: &Value,
    ) -> Result<Option<Value>> {
        slot.contract
            .value_in_bound_dimension(held, self.bound_types())
    }

    /// Its scene's input with this id - see [`input_id`].
    pub fn scene_input(&self, input: InputId) -> Option<&InputSlot> {
        self.scene_inputs()
            .find(|slot| input_id(slot.contract.id.as_str()) == input)
    }

    /// The inputs of its scene a value or a wire sets, in declaration
    /// order, those no wire feeds included (a Value's value): not the ones
    /// playing an inherited role ([`Self::inherited_inputs`]).
    pub fn scene_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        (self.interface().into_iter()).flat_map(|interface| interface.positional_inputs())
    }

    /// The inputs of its scene playing an inherited role (its time, its
    /// render size...): drawn dimmed, on Auto - what the graph holding the
    /// UiNode inherits in turn - unless a wire overrides one.
    pub fn inherited_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        (self.interface().into_iter())
            .flat_map(|interface| interface.inputs.iter())
            .filter(|input| input.contract.role.as_ref().is_some_and(Role::is_inherited))
    }

    /// The outputs of its scene; none while it is not ready.
    pub fn scene_outputs(&self) -> impl Iterator<Item = &OutputSlot> {
        (self.interface().into_iter()).flat_map(|interface| interface.outputs.iter())
    }

    /// The input pins to draw and wire: [`Self::scene_inputs`] a wire may
    /// feed, each split one followed by its members' pins, a generic one of
    /// the type it is bound to, then [`Self::inherited_inputs`].
    pub fn input_pins(&self) -> Vec<Pin<InputId>> {
        let slots = self
            .scene_inputs()
            .filter(|slot| {
                slot.contract.takes_a_wire() && !self.is_implicit_input(&slot.contract.id)
            })
            .map(|slot| SlotPin {
                id: &slot.contract.id,
                label: slot.label(self.dimension()).into_owned(),
                canvas_label: slot.pin_label(self.dimension()).map(Cow::into_owned),
                slot_type: self.shown_type(slot),
                archetype_part: slot.archetype_part(),
            });
        let mut pins = self.pins_of(Side::Input, slots, |path| input_id(&path.to_string()));
        let implicit =
            (self.scene_inputs()).filter(|slot| self.is_implicit_input(&slot.contract.id));
        pins.extend(self.inherited_inputs().chain(implicit).map(|slot| {
            let contract = &slot.contract;
            let label = slot.label(self.dimension()).into_owned();
            Pin {
                id: input_id(contract.id.as_str()),
                path: SlotPath::of_slot(contract.id.clone()),
                slot_type: contract.slot_type(),
                canvas_label: Some(label.clone()),
                label,
                kind: PinKind::Inherited,
                archetype_part: None,
            }
        }));
        pins
    }

    /// The output pins to draw and wire, as [`Self::input_pins`]: each of
    /// the type its placement gives it.
    pub fn output_pins(&self) -> Vec<Pin<OutputId>> {
        let slots =
            self.scene_outputs()
                .zip(&self.binding.output_types)
                .map(|(slot, slot_type)| SlotPin {
                    id: &slot.contract.id,
                    label: slot.label(self.dimension()).into_owned(),
                    canvas_label: slot.pin_label(self.dimension()).map(Cow::into_owned),
                    slot_type: slot_type.clone(),
                    archetype_part: slot.archetype_part(),
                });
        self.pins_of(Side::Output, slots, |path| output_id(&path.to_string()))
    }

    /// The input pin with this id - see [`Pin::id`].
    // TODO(Editor) builds every pin of the UiNode to find one, once per wire
    // a caller looks up: keep the pins with the interface instead.
    pub fn input_pin(&self, input: InputId) -> Option<Pin<InputId>> {
        self.input_pins().into_iter().find(|pin| pin.id == input)
    }

    pub fn output_pin(&self, output: OutputId) -> Option<Pin<OutputId>> {
        self.output_pins().into_iter().find(|pin| pin.id == output)
    }

    /// The encoding what its output `output` gives arrives in where it is known before it runs,
    /// as its placement says (`Interface::arriving_encoding`); `None` for a member of an output,
    /// and while its pins are not known.
    pub fn output_encoding(&self, output: OutputId) -> Option<CodeEncoding> {
        let pin = self.output_pin(output)?;
        if !pin.path.member.is_root() {
            return None;
        }
        let interface = self.interface()?;
        let contract = interface.output_contract_at(&pin.path)?;
        // Its placement failing leaves it unbound: what arrives is not known yet.
        (interface.arriving_encoding(contract, &self.binding.bound_types)).ok()?
    }

    /// The type of the pin at `path` on `side`, if it draws one there.
    pub fn pin_type_at(&self, side: Side, path: &SlotPath) -> Option<SlotType> {
        match side {
            Side::Input => find_pin_type(self.input_pins(), path),
            Side::Output => find_pin_type(self.output_pins(), path),
        }
    }

    fn pins_of<'a, Id>(
        &self,
        side: Side,
        slots: impl Iterator<Item = SlotPin<'a>>,
        id_of: impl Fn(&SlotPath) -> Id + Copy,
    ) -> Vec<Pin<Id>> {
        let mut pins = Vec::new();
        for slot in slots {
            let address = PinAddress {
                side,
                path: SlotPath::of_slot(slot.id.clone()),
            };
            self.push_pins(address, slot, id_of, &mut pins);
        }
        pins
    }

    /// The pin at `address`, then its members' when it is split, depth first.
    fn push_pins<Id>(
        &self,
        address: PinAddress,
        slot: SlotPin<'_>,
        id_of: impl Fn(&SlotPath) -> Id + Copy,
        pins: &mut Vec<Pin<Id>>,
    ) {
        let members = match &slot.slot_type {
            SlotType::Bundle { bundle, optional } if self.split_pins.contains(&address) => bundle
                .members()
                .iter()
                .map(|member| {
                    (
                        member.id.clone(),
                        member.slot_type.clone().optional_if(*optional),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        pins.push(Pin {
            id: id_of(&address.path),
            path: address.path.clone(),
            slot_type: slot.slot_type,
            label: slot.label.clone(),
            canvas_label: slot.canvas_label.clone(),
            kind: if members.is_empty() {
                PinKind::Plain
            } else {
                PinKind::Split
            },
            archetype_part: slot.archetype_part,
        });
        for (id, member_type) in members {
            let member = PinAddress {
                side: address.side,
                path: address.path.then(&id),
            };
            let member_slot = SlotPin {
                id: &id,
                label: format!("{}.{id}", slot.label),
                canvas_label: Some(match &slot.canvas_label {
                    Some(label) => format!("{label}.{id}"),
                    None => id.to_string(),
                }),
                slot_type: member_type,
                archetype_part: None,
            };
            self.push_pins(member, member_slot, id_of, pins);
        }
    }
}

/// The pins of a UiNode placing the rule `rule` in a particle scene of `dimension`, as `entries`
/// holds the rule (`HeldRule::interface_in`).
fn rule_interface(
    entries: &DerivedEntries,
    rule: SceneId,
    dimension: Option<Dimension>,
) -> InterfaceState {
    let Some(derived) = entries.rules.get(&rule) else {
        return InterfaceState::Failed(no_rule_error(entries, rule));
    };
    let Some(dimension) = dimension else {
        return InterfaceState::Failed(internal_error!(
            "the rule '{}' is placed outside a particle scene",
            derived.name
        ));
    };
    match &derived.rule {
        Ok(rule) => rule.interface_in(dimension),
        Err(error) => InterfaceState::Failed(error.clone()),
    }
}

/// Why a Rule UiNode placing the entry `entry` finds no rule there: its scene does not load - gone
/// among it - or plays no simulation role.
fn no_rule_error(entries: &DerivedEntries, entry: SceneId) -> Error {
    let scene_failure = match entries.scenes.get(entry) {
        Ok(scene) => scene.interface().failure().cloned(),
        Err(error) => Some(error),
    };
    if let Some(error) = scene_failure {
        return error;
    }
    let plays_no_role = match entries.name(entry) {
        Some(name) => user_error!("'{name}' plays no simulation role: it is no particle rule"),
        None => user_error!("this entry plays no simulation role: it is no particle rule"),
    };
    plays_no_role.fix("place it as a scene, in a node graph")
}

fn find_pin_type<Id>(pins: Vec<Pin<Id>>, path: &SlotPath) -> Option<SlotType> {
    pins.into_iter()
        .find(|pin| &pin.path == path)
        .map(|pin| pin.slot_type)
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
