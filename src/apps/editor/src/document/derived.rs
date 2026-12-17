//! What the projection derives of a placement or of a UiNode intrinsic to its scene, beside what
//! the user authored on it: its interface, drawn as its pins, and how its placement binds it.

use super::node::name_of_kind;
use super::{
    AuthoredSceneSpec, AuthoredUiNode, DerivedEntries, NestedPlacement, NodeId, Pin, PinAddress,
    PinKind, Placement, PlacementAt, PlacementValues, ProjectedValues, SceneId, StoredKind, UiNode,
    input_id, output_id,
};
use compiler::particles::drive_toggle_id;
use coollab_formats::ui_graph::ParticleRole;
use coollab_formats::{
    AuthoredSceneKind, HoldsPlaced, ParticleScene, PinsFrom, UiNodeKindOf, picker_defaults_arriving,
};
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::InterfaceState;
use slots::prelude::{BoolValue, Value, hash_value};
use slots::{
    ArchetypePart, Arriving, Binding, BoundTypes, CodeEncoding, Dimension, ElementRole, InputSlot,
    Interface, OutputSlot, Role, Side, SlotId, SlotPath, SlotType, UserWires,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{Error, Result, internal_error, user_error};

use super::slot_takes;

/// What the projection derives of a placement or of a UiNode intrinsic to its scene, held beside
/// what the user authored on it: in a placement's values ([`ProjectedValues`]), wherever it is
/// placed, or in the canvas UiNode of one intrinsic to its scene ([`ProjectedNode`]). Never
/// edited, never stored. What only a placement has - its pickers' defaults - is empty for a UiNode
/// intrinsic to its scene.
#[derive(Clone, Debug)]
pub struct Derived {
    /// The slots of the scene it places, of the rule it places, or an
    /// Input's or Output's own (`UiNodeKind::own_interface`). Taken from the same `Scene`
    /// compilation places - the same reflection of a rule its particle scene compiles - so the
    /// pins drawn and the pins compiled cannot disagree. Not ready while a task
    /// reflects its rule, or when it fails, which callers must read as
    /// "nothing known" rather than "this UiNode takes nothing". See
    /// `181-Pins Belong to the Node.md`.
    interface: InterfaceState,
    /// The dimension a Rule UiNode's placement binds its pins following the dimension to: its
    /// particle scene's. `None` for any other, bound to what is wired into it. Set with
    /// `interface`.
    rule_dimension: Option<Dimension>,
    /// The kind of the scene it is placed in. Set with `interface`.
    placed_in_kind: AuthoredSceneKind,
    /// How its placement binds its scene's interface (`Interface::binding`, which the compile
    /// places it by): each generic input bound to what is wired or nested into it, else
    /// to what its picker places unwired, and the type of each of its outputs; its pins show it.
    /// Unbound but for its dimension while it does not place, its pins then showing the types
    /// they declare. Set by the projection, with [`Self::set_binding`].
    binding: Binding,
    /// What arrives from the function each of its scene's pickers of a single value places while
    /// nothing is wired into it (`coollab_formats::picker_defaults_arriving`, which the compile
    /// places it with): what its placement binds such an input to, unwired. Set with
    /// `interface`.
    pub(super) picker_defaults: BTreeMap<SlotId, Arriving>,
    /// What it is to the system of the particle scene it is placed in: a
    /// pack's pins are a rule's (`coollab_formats::ParticleScene::pack_pins`),
    /// a renderer's particles an input its scene feeds while no wire does
    /// ([`Self::is_implicit_input`]); `Ordinary` in a graph scene. Set with
    /// `interface`.
    particle_role: ParticleRole,
    /// Its inputs taking the arguments of the function every wire out of it reads it as
    /// (`slots::Interface::read_as_function_by`): none where one reads its value, which reads
    /// them as they are. Derived by the projection, with what each wire takes.
    pub(super) function_arguments: BTreeSet<SlotId>,
    /// What the user wired into each of its inputs, by its type: never what it owns, a default or
    /// a pick, which an argument replaces. What decides whether a wire out of it reads it as a
    /// function (`slots::PassableScene`). Derived by the projection.
    pub(super) user_wires: UserWires,
    /// The input pins to draw and wire, cached with what they are read from ([`Self::input_pins`]).
    input_pins: Vec<Pin<InputId>>,
    /// The output pins to draw and wire, cached as [`Self::input_pins`].
    output_pins: Vec<Pin<OutputId>>,
}

impl Derived {
    /// Nothing known yet: what [`Self::refresh`] fills.
    pub(super) fn pending() -> Self {
        Self {
            interface: InterfaceState::Pending,
            rule_dimension: None,
            placed_in_kind: AuthoredSceneKind::Graph,
            binding: Binding::default(),
            picker_defaults: BTreeMap::new(),
            particle_role: ParticleRole::Ordinary,
            function_arguments: BTreeSet::new(),
            user_wires: UserWires::default(),
            input_pins: Vec::new(),
            output_pins: Vec::new(),
        }
    }

    /// What is derived of something intrinsic to its scene declaring `interface` itself, outside
    /// any canvas: a Switcher's layer. Unbound but for its dimension, as nothing is wired into it.
    pub(super) fn of_own(interface: Result<Interface>) -> Self {
        let mut derived = Self::pending();
        derived.interface = interface.map(Arc::new).into();
        if let Some(interface) = derived.interface.ready() {
            derived.binding = interface.unbound_binding();
        }
        derived.cache_pins(&BTreeSet::new());
        derived
    }

    /// Reads its interface again, from the scene or the rule `kind` places as `entries` now
    /// derives it, or from `kind` itself, and what of it a scene such as `placed_in` feeds
    /// itself, its pins split as `split_pins` says. An Input or Output whose pins cannot be drawn
    /// (a Bundle) fails, saying why. What the projection derives from the wires is kept, until it
    /// derives it again.
    pub(super) fn refresh<P: HoldsPlaced>(
        &mut self,
        entries: &DerivedEntries,
        kind: &UiNodeKindOf<P>,
        placed_in: AuthoredSceneSpec,
        split_pins: &BTreeSet<PinAddress>,
    ) {
        let role = match placed_in.kind() {
            AuthoredSceneKind::Particles => entries.particle_role(kind),
            AuthoredSceneKind::Graph | AuthoredSceneKind::Switcher => ParticleRole::Ordinary,
        };
        let rule_dimension = match placed_in {
            AuthoredSceneSpec::Particles(settings) if kind.rule().is_some() => {
                Some(settings.dimension)
            }
            AuthoredSceneSpec::Particles(_)
            | AuthoredSceneSpec::Graph
            | AuthoredSceneSpec::Switcher => None,
        };
        self.interface = interface_of(entries, kind, &role, rule_dimension);
        self.rule_dimension = rule_dimension;
        self.placed_in_kind = placed_in.kind();
        self.particle_role = role.without_scene();
        // What its pickers place while nothing is wired into them, as `entries` now derives the
        // scenes: their defaults.
        self.picker_defaults = match kind.scene() {
            Some(scene) if self.interface().is_some() => {
                picker_defaults_arriving(&entries.scenes, &scene, &mut Vec::new())
                    // A default missing or not loading places none: its pins show the types its
                    // scene declares, and the compile of this UiNode reports the same error.
                    .unwrap_or_else(|_| BTreeMap::new())
            }
            _ => BTreeMap::new(),
        };
        let binding = match self.interface.ready() {
            // Unbound but for its dimension until the projection binds it.
            Some(interface) => interface
                .binding(rule_dimension, |_| None)
                .unwrap_or_else(|_| interface.unbound_binding()),
            None => Binding::default(),
        };
        self.binding = binding;
        self.cache_pins(split_pins);
    }

    /// Binds its scene as `binding` says, its pins split as `split_pins` says. Returns whether its
    /// binding changed.
    pub(super) fn set_binding(
        &mut self,
        binding: Binding,
        split_pins: &BTreeSet<PinAddress>,
    ) -> bool {
        if self.binding == binding {
            return false;
        }
        self.binding = binding;
        self.cache_pins(split_pins);
        true
    }

    /// Derives its pins again, from its interface and its binding, split as `split_pins` says:
    /// after either changes, or the pins split.
    pub(super) fn cache_pins(&mut self, split_pins: &BTreeSet<PinAddress>) {
        self.input_pins = self.computed_input_pins(split_pins);
        self.output_pins = self.computed_output_pins(split_pins);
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

    /// The interface of the scene it places, or its own, in both dimensions: its slots' fields
    /// are read in [`Self::dimension`]. `None` while it is not ready.
    pub fn interface(&self) -> Option<&Interface> {
        self.interface.ready().map(Arc::as_ref)
    }

    pub fn interface_state(&self) -> &InterfaceState {
        &self.interface
    }

    /// Whether it may be disabled: a rule, a Table of particles - a
    /// population or a spawner - or a pack, for now.
    pub fn may_be_disabled(&self) -> bool {
        self.particle_role.is_system_part()
    }

    /// The values its compile-time inputs take where `slot_values` sets one on them (a rule's
    /// `drive_<role>` toggles), by slot: what the compile reads of its slot values. One whose
    /// input is gone, or no longer fits, is left out: the compile takes the default, as the input
    /// does.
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
    pub fn rule_dimension(&self) -> Option<Dimension> {
        self.rule_dimension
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

    /// The input pins to draw and wire, split as the user split them: [`Self::scene_inputs`] a
    /// wire may feed, each split one followed by its members' pins, a generic one of the type it
    /// is bound to, then [`Self::inherited_inputs`].
    pub fn input_pins(&self) -> &[Pin<InputId>] {
        &self.input_pins
    }

    /// The output pins to draw and wire, as [`Self::input_pins`]: each of the type its placement
    /// gives it.
    pub fn output_pins(&self) -> &[Pin<OutputId>] {
        &self.output_pins
    }

    /// The input pin with this id - see [`Pin::id`].
    pub fn input_pin(&self, input: InputId) -> Option<&Pin<InputId>> {
        self.input_pins.iter().find(|pin| pin.id == input)
    }

    pub fn output_pin(&self, output: OutputId) -> Option<&Pin<OutputId>> {
        self.output_pins.iter().find(|pin| pin.id == output)
    }

    /// The encoding what its output `output` gives arrives in where it is known before it runs,
    /// as its placement says (`Interface::arriving_encoding`); `None` for a member of an output,
    /// and while its pins are not known.
    pub fn output_encoding(&self, output: OutputId) -> Option<CodeEncoding> {
        self.output_encoding_at(&self.output_pin(output)?.path)
    }

    /// The type of the pin at `path` on `side`, if it draws one there.
    pub fn pin_type_at(&self, side: Side, path: &SlotPath) -> Option<&SlotType> {
        match side {
            Side::Input => find_pin_type(&self.input_pins, path),
            Side::Output => find_pin_type(&self.output_pins, path),
        }
    }

    /// [`Self::input_pins`], with the Bundle pins `split_pins` splits.
    fn computed_input_pins(&self, split_pins: &BTreeSet<PinAddress>) -> Vec<Pin<InputId>> {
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
        let mut pins = pins_of(split_pins, Side::Input, slots, |path| {
            input_id(&path.to_string())
        });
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

    /// [`Self::output_pins`], with the Bundle pins `split_pins` splits.
    fn computed_output_pins(&self, split_pins: &BTreeSet<PinAddress>) -> Vec<Pin<OutputId>> {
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
        pins_of(split_pins, Side::Output, slots, |path| {
            output_id(&path.to_string())
        })
    }

    /// The encoding what its output at `path` gives arrives in where it is known before it runs,
    /// as its placement says (`Interface::arriving_encoding`); `None` for a member of an output,
    /// and while its pins are not known.
    fn output_encoding_at(&self, path: &SlotPath) -> Option<CodeEncoding> {
        if !path.member.is_root() {
            return None;
        }
        let interface = self.interface()?;
        let contract = interface.output_contract_at(path)?;
        // Its placement failing leaves it unbound: what arrives is not known yet.
        (interface.arriving_encoding(contract, &self.binding.bound_types)).ok()?
    }
}

/// A UiNode of a canvas: what the user authored on it, and what the projection derives of it. The
/// payload of its scene's graph: what the canvas draws, and what reads its pins and the values set
/// on them. A placement carries its pins beside what is set on it ([`ProjectedValues`]), those
/// nested in its inputs included.
#[derive(Clone, Debug)]
pub struct ProjectedNode {
    pub node: UiNode,
    /// What the projection derives of a UiNode intrinsic to its scene. Pending for a placement,
    /// which holds its own ([`ProjectedValues::derived`]): read [`Self::derived`].
    own_derived: Derived,
}

impl ProjectedNode {
    /// The UiNode `id` as `authored` places it, nothing nested in its inputs, its pins read from
    /// `entries`. `id` is what separates two placements of one scene: it keys the values
    /// of its unwired inputs. `placed_in` is what the scene it is placed in is: its kind, and for
    /// a particle scene, its dimension.
    pub fn new(
        entries: &DerivedEntries,
        authored: AuthoredUiNode,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) -> Self {
        Self::with_nested(entries, authored, BTreeMap::new(), id, placed_in)
    }

    /// [`Self::new`], with `nested` in its inputs.
    pub(super) fn with_nested(
        entries: &DerivedEntries,
        authored: AuthoredUiNode,
        nested: BTreeMap<SlotId, NestedPlacement>,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) -> Self {
        let mut node = authored.into_ui_node(id, String::new());
        *node.nested_mut() = nested;
        let mut projected = Self {
            node,
            own_derived: Derived::pending(),
        };
        projected.refresh_from_entries(entries, id, placed_in);
        projected
    }

    /// What the projection derives of it: its placement's, or its own for a UiNode intrinsic to
    /// its scene.
    pub fn derived(&self) -> &Derived {
        match self.node.placement() {
            Some(placement) => &placement.values.derived,
            None => &self.own_derived,
        }
    }

    /// As [`Self::derived`], to edit, with the pins it splits.
    pub(super) fn derived_mut(&mut self) -> (&mut Derived, &BTreeSet<PinAddress>) {
        let UiNode {
            kind, split_pins, ..
        } = &mut self.node;
        let derived = match kind.placement_mut() {
            Some(placement) => &mut placement.values.derived,
            None => &mut self.own_derived,
        };
        (derived, split_pins)
    }

    /// What it derives, to read, and the placements nested in its inputs, to edit.
    pub(super) fn derived_and_nested_mut(
        &mut self,
    ) -> (&Derived, &mut BTreeMap<SlotId, NestedPlacement>) {
        let UiNode {
            kind, own_nested, ..
        } = &mut self.node;
        match kind.placement_mut() {
            Some(placement) => (&placement.values.derived, &mut placement.nested),
            None => (&self.own_derived, own_nested),
        }
    }

    /// Reads what the projection derives of it and of each placement nested in it again from what
    /// `entries` now derives ([`Derived::refresh`]), and their labels with it.
    pub(super) fn refresh_from_entries(
        &mut self,
        entries: &DerivedEntries,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) {
        self.refresh_without_nested(entries, id, placed_in);
        for nested in self.node.nested_mut().values_mut() {
            refresh_placement(&mut nested.placement, entries, placed_in);
        }
    }

    /// [`Self::refresh_from_entries`], leaving the placements nested in it as they are.
    pub(super) fn refresh_without_nested(
        &mut self,
        entries: &DerivedEntries,
        id: NodeId,
        placed_in: AuthoredSceneSpec,
    ) {
        let kind = self.node.kind.to_stored();
        let (derived, split_pins) = self.derived_mut();
        derived.refresh(entries, &kind, placed_in, split_pins);
        let label = format!(
            "{} #{id}",
            self.node.name_with(self.derived().interface(), entries)
        );
        if let Some(placement) = self.node.kind.placement_mut() {
            placement.label = label;
        }
    }

    /// What it sets on its inputs, read through its pins: its placement's, or its own for a
    /// UiNode intrinsic to its scene.
    pub fn input_values(&self) -> InputValues<'_> {
        match self.node.placement() {
            Some(placement) => InputValues::of_placement(placement),
            None => InputValues {
                slot_values: &self.node.own_values,
                values_set_by_owner: self.node.values_set_by_owner(),
                derived: &self.own_derived,
            },
        }
    }

    /// What the user named it, see [`UiNode::name_with`].
    pub fn name(&self, entries: &DerivedEntries) -> String {
        self.node.name_with(self.derived().interface(), entries)
    }

    /// Whether it holds a filter it may not (`ParticleRole::may_hold_a_filter`): a rule become a
    /// spawner, a UiNode pasted or merged where it takes none.
    pub fn holds_a_filter_it_does_not_take(&self) -> bool {
        !self.node.filter.lets_every_particle_pass()
            && !self.derived().particle_role.may_hold_a_filter()
    }

    /// The roles the system of the particle scene it places drives, for a
    /// UiNode placing one as a system of its own, not a pack, in a particle
    /// scene: set inside that scene, not here. None for any other UiNode -
    /// a graph scene's never shows what particles drive -, or a particle
    /// scene that does not load.
    pub fn roles_driven_inside<'e>(&self, entries: &'e DerivedEntries) -> &'e [ElementRole] {
        let derived = self.derived();
        let (ParticleRole::Ordinary, AuthoredSceneKind::Particles) =
            (&derived.particle_role, derived.placed_in_kind)
        else {
            return &[];
        };
        (self.node.scene())
            .and_then(|scene| entries.particle_scenes.get(&scene))
            .map_or(&[], |particles| particles.driven_roles())
    }
}

/// Reads what the projection derives of `placement`, nested in an input, and of each placement
/// nested in it in turn, again from what `entries` now derives, placed in a scene such as
/// `placed_in`; and their labels with it.
pub(super) fn refresh_placement(
    placement: &mut Placement,
    entries: &DerivedEntries,
    placed_in: AuthoredSceneSpec,
) {
    refresh_one_placement(placement, entries, placed_in);
    for nested in placement.nested.values_mut() {
        refresh_placement(&mut nested.placement, entries, placed_in);
    }
}

/// [`refresh_placement`], leaving the placements nested in it as they are.
pub(super) fn refresh_one_placement(
    placement: &mut Placement,
    entries: &DerivedEntries,
    placed_in: AuthoredSceneSpec,
) {
    let kind = StoredKind::Placement(placement.placed.clone());
    (placement.values.derived).refresh(entries, &kind, placed_in, &BTreeSet::new());
    let id = NodeId::placing(placement.id);
    let name = name_of_kind(&kind, placement.values.derived.interface(), entries);
    placement.label = format!("{name} #{id}");
}

/// A placement, wherever it is placed ([`Document::placement`](super::Document::placement)): what
/// the Inspector and the commands on a placement read. It holds what the projection derives of it.
#[derive(Clone, Debug)]
pub struct PlacementView<'a> {
    pub placement: &'a Placement,
    pub at: PlacementAt,
}

impl<'a> PlacementView<'a> {
    /// The project's entry it places, as a scene, a pack or a rule; `None` for a scene it holds
    /// inline.
    pub fn placed_entry(&self) -> Option<SceneId> {
        self.placement.placed.placed_entry()
    }

    /// What the projection derives of it: its pins.
    pub fn derived(&self) -> &'a Derived {
        &self.placement.values.derived
    }

    /// What it sets on its inputs, read through its pins.
    pub fn input_values(&self) -> InputValues<'a> {
        InputValues::of_placement(self.placement)
    }

    /// What the user named it, as [`UiNode::name_with`] names a UiNode.
    pub fn name(&self, entries: &DerivedEntries) -> String {
        let kind = StoredKind::Placement(self.placement.placed.clone());
        name_of_kind(&kind, self.derived().interface(), entries)
    }
}

/// What a placement, or a UiNode intrinsic to its scene, sets on its inputs, read through the
/// pins the projection derives of it.
#[derive(Clone, Copy, Debug)]
pub struct InputValues<'a> {
    slot_values: &'a BTreeMap<InputId, Value>,
    /// The values its owner's default sets on its inputs: none but for a placement.
    values_set_by_owner: &'a BTreeMap<SlotId, serde_json::Value>,
    derived: &'a Derived,
}

impl<'a> InputValues<'a> {
    /// What `placement` sets on its inputs, read through its pins.
    pub(super) fn of_placement(placement: &'a Placement) -> Self {
        let ProjectedValues {
            values: PlacementValues { slot_values, .. },
            derived,
        } = &placement.values;
        Self {
            slot_values,
            values_set_by_owner: &placement.values_set_by_owner,
            derived,
        }
    }

    /// What something intrinsic to its scene outside any canvas - a Switcher's layer - sets on
    /// its inputs, `slot_values`, read through `derived`.
    pub(super) fn of_intrinsic(
        slot_values: &'a BTreeMap<InputId, Value>,
        derived: &'a Derived,
    ) -> Self {
        static NONE_SET_BY_OWNER: BTreeMap<SlotId, serde_json::Value> = BTreeMap::new();
        Self {
            slot_values,
            values_set_by_owner: &NONE_SET_BY_OWNER,
            derived,
        }
    }

    /// What the projection derives of what they are set on: the pins they are read through.
    pub fn derived(self) -> &'a Derived {
        self.derived
    }

    /// The value set on `input`; `None` when it is at its default.
    pub fn slot_value(self, input: InputId) -> Option<&'a Value> {
        self.slot_values.get(&input)
    }

    /// Feeds `hasher` every value set on its inputs, each by its input.
    pub fn hash_slot_values(self, hasher: &mut impl Hasher) {
        for (input, value) in self.slot_values {
            input.hash(hasher);
            hash_value(value, hasher);
        }
    }

    /// The values its compile-time inputs take where one is set on them
    /// (a rule's `drive_<role>` toggles), by slot - see [`Derived::compile_time_values_of`].
    pub fn compile_time_values(self) -> BTreeMap<SlotId, Value> {
        self.derived.compile_time_values_of(self.slot_values)
    }

    /// A rule's or a pack's `drive_<role>` toggles: each attribute it can
    /// drive, the input turning it on, and whether it is on; none for any other
    /// UiNode.
    pub fn drive_toggles(self) -> Vec<(ElementRole, SlotId, bool)> {
        if !self.derived.particle_role.has_drive_toggles() {
            return Vec::new();
        }
        ElementRole::iter()
            .filter_map(|role| {
                let id = drive_toggle_id(role);
                let slot = (self.derived.scene_inputs()).find(|slot| slot.contract.id == id)?;
                let Value::Bool(BoolValue(on)) = *self.slot_value_or_default(slot)?.0 else {
                    return None;
                };
                Some((role, id, on))
            })
            .collect()
    }

    /// The value set on `slot`, when it is of the type the input takes now -
    /// inside its domain or not.
    pub fn slot_value_if_it_fits(self, slot: &InputSlot) -> Option<&'a Value> {
        (self.slot_value(input_id(slot.contract.id.as_str())))
            .filter(|value| slot_takes(slot, value))
    }

    /// The value `slot` takes: the one set on it, else the one its owner's default function sets
    /// on it, else its default; `None` for an input only a wire feeds. A value that no longer
    /// fits the input comes back with the error saying why: of another type (its shader changed
    /// the input's type since it was set), the input takes its default; outside
    /// the input's domain (a scene update narrowed it), it is brought into it.
    pub fn slot_value_or_default<'s>(
        self,
        slot: &'s InputSlot,
    ) -> Option<(Cow<'s, Value>, Option<Error>)>
    where
        'a: 's,
    {
        let dimension = self.derived.dimension();
        let default = slot.fields(dimension).default.as_ref()?;
        Some(match self.slot_value(input_id(slot.contract.id.as_str())) {
            // What its owner's default declares, read as the scene's default is - one that no
            // longer reads leaves the scene's, and says so.
            None => match self.values_set_by_owner.get(&slot.contract.id) {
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
            // TODO(Library) a Number set on a slot whose type became a Duration or a Frequency
            // read as seconds or hertz rather than dropped, so that Init Lifetime's `lifetime`
            // becomes a Duration, and Spawn at Rate's and Spray's `rate` Frequencies, keeping what
            // a project set on them (an oscillator's `period` stays a Number: it is in the units
            // of what is wired into its `x`, not a time).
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
    /// own input (`own_value_input`).
    pub fn own_value(self) -> Option<(Cow<'a, Value>, Option<Error>)> {
        self.unwired_value(&SlotPath::of_slot(coollab_formats::value_input_id()))
    }

    /// What the compiled graph reads for its input `slot` while nothing is
    /// wired into it - the value set on it, or its default - a Value's value
    /// and an Input's default among them; and why a value set no longer
    /// fits, when it does not. `None` where nothing is set: an input only a
    /// wire can feed, a member of a split input.
    pub fn unwired_value(self, slot: &SlotPath) -> Option<(Cow<'a, Value>, Option<Error>)> {
        // TODO(Slots) the editor sets no value on a member's pin yet.
        if !slot.member.is_root() {
            return None;
        }
        let input = self.derived.scene_input(input_id(slot.slot.as_str()))?;
        let (held, misfit) = self.slot_value_or_default(input)?;
        Some(match self.derived.value_in_bound_dimension(input, &held) {
            Ok(Some(projected)) => (Cow::Owned(projected), misfit),
            Ok(None) => (held, misfit),
            Err(error) => (held, Some(error)),
        })
    }
}

/// A slot [`pins_of`] draws pins for, the slot and its members when it is split.
struct SlotPin<'a> {
    id: &'a SlotId,
    label: String,
    canvas_label: Option<String>,
    slot_type: SlotType,
    archetype_part: Option<ArchetypePart>,
}

/// The pins of `slots` on `side`, each followed by its members' where `split_pins` splits it.
fn pins_of<'a, Id>(
    split_pins: &BTreeSet<PinAddress>,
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
        push_pins(split_pins, address, slot, id_of, &mut pins);
    }
    pins
}

/// The pin at `address`, then its members' when it is split, depth first.
fn push_pins<Id>(
    split_pins: &BTreeSet<PinAddress>,
    address: PinAddress,
    slot: SlotPin<'_>,
    id_of: impl Fn(&SlotPath) -> Id + Copy,
    pins: &mut Vec<Pin<Id>>,
) {
    let members = match &slot.slot_type {
        SlotType::Bundle { bundle, optional } if split_pins.contains(&address) => bundle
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
        push_pins(split_pins, member, member_slot, id_of, pins);
    }
}

fn find_pin_type<'a, Id>(pins: &'a [Pin<Id>], path: &SlotPath) -> Option<&'a SlotType> {
    (pins.iter())
        .find(|pin| &pin.path == path)
        .map(|pin| &pin.slot_type)
}

/// The interface of a UiNode of `kind` playing `role` in the scene it is placed in: a pack's is
/// a rule's, failing when its scene's Inputs collide with it; a scene's as `entries` holds it,
/// its last while pending, so its pins do not flicker; a rule's reflected in `rule_dimension`;
/// else its own.
fn interface_of<P: HoldsPlaced>(
    entries: &DerivedEntries,
    kind: &UiNodeKindOf<P>,
    role: &ParticleRole<&ParticleScene>,
    rule_dimension: Option<Dimension>,
) -> InterfaceState {
    match (role, kind.pins_from()) {
        (ParticleRole::Pack(scene), _) => scene.pack_pins().cloned().into(),
        (_, PinsFrom::Scene(scene)) => match entries.scenes.get(scene) {
            Ok(scene) => scene.latest_interface().cloned(),
            // Two sessions merged: one removed the scene the other placed.
            Err(_) => InterfaceState::Failed(
                user_error!("the scene it places is no longer in the project")
                    .fix("delete the node"),
            ),
        },
        (_, PinsFrom::Rule(rule)) => rule_interface(entries, rule, rule_dimension),
        (_, PinsFrom::Own(own)) => own.map(Arc::new).into(),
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
