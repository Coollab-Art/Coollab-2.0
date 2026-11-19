//! A UiNode the user placed - what they authored and the pins of the scene it
//! places - and the pin ids and helpers the commands place UiNodes with.
//!
//! A *slot* is one of the scene's inputs or outputs; a *pin* is what the
//! canvas draws and wires: a slot, or a member of a Bundle slot the user
//! split, drawn under it (`PinAddress`).

use super::{NodeId, SceneId};
use compiler::variable_id_of_unwired_pin;
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::CallableScenes;
use slots::prelude::{Value, ValueMetadata};
use slots::{
    ArchetypePart, BoundTypes, FunctionSlot, InputSlot, Interface, OutputContent, OutputSlot, Role,
    Shape, Side, SlotId, SlotPath, SlotType,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, user_error};
use variables::prelude::VariableId;

/// A UiNode the user placed: what they authored on it, and the slots of the
/// scene it places, drawn as its pins.
#[derive(Clone, Debug)]
pub struct GraphNode {
    pub(super) authored: AuthoredNode,
    /// The values the user set on the UiNode's value pins, keyed by input, only
    /// where they differ from the pin's default. Beside `authored` rather than
    /// in it: setting one changes nothing the UiNode compiles to, so it never
    /// recompiles. The blackboard is filled from these, see
    /// `210-Authored and Live Values.md`. A value whose pin is gone after a
    /// reload stays, like a wire into a missing input.
    pub(super) pin_values: BTreeMap<InputId, Value>,
    /// The Bundle pins the user split, each drawn with its members' pins
    /// under it. Beside `authored`, in a map of its own in the document, so
    /// two people splitting two pins both keep theirs. A split whose pin is
    /// gone after a reload stays, like a wire into a missing input.
    pub(super) split_pins: BTreeSet<PinAddress>,
    /// The slots of the scene it places. Derived, never edited: taken from
    /// the same `CallableScene` compilation places, so the pins drawn and the
    /// pins compiled cannot disagree. `None` while the scene is missing or
    /// does not load (its source no longer parses), which callers must read
    /// as "nothing known yet" rather than "this UiNode takes nothing".
    /// See `181-Pins Belong to the Node.md`.
    pub(super) interface: Option<Arc<Interface>>,
    /// The types its scene's generic inputs are bound to by what is wired
    /// into them, which its pins show (`Interface::bind`); empty while
    /// nothing binds them, its pins showing the types they declare. Derived
    /// by the projection, from the wires shown, as the compile binds them
    /// (`coollab_formats::ui_graph`).
    pub(super) bound_types: BoundTypes,
    /// Its inputs reading one row at a time of the Table, or the column,
    /// wired into them: the UiNode is applied to every row, each of its
    /// outputs a column (`coollab_formats::ui_graph::reads_rows`). Derived
    /// by the projection with `bound_types`.
    pub(super) inputs_reading_rows: BTreeSet<InputId>,
    /// What separates this UiNode from the other placements of its scene: the
    /// variable-ID scope of its unwired pins. Set with `interface`.
    pub(super) instance_label: String,
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AuthoredNode {
    /// Runs a scene of the project: a copy of a library entry, or a scene the
    /// user imported.
    Scene(SceneNode),
    // Future: Gradient, ImagePreview, ScriptBlock, ...
}

impl AuthoredNode {
    /// The project's scenes it runs: the one it places, and those picked
    /// for its function slots.
    pub fn scenes(&self) -> Vec<SceneId> {
        match self {
            AuthoredNode::Scene(node) => std::iter::once(node.scene)
                .chain(node.picks.values().copied())
                .collect(),
        }
    }

    /// The same UiNode, running the scenes `rename` maps its own to: what
    /// moving it to another project does, where the scenes have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        match &mut self {
            AuthoredNode::Scene(node) => {
                node.scene = rename(node.scene);
                for picked in node.picks.values_mut() {
                    *picked = rename(*picked);
                }
            }
        }
        self
    }
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneNode {
    pub scene: SceneId,
    /// The scene picked for each function slot of its scene
    /// (`slots::FunctionSlot`), which it calls: authored, so picking
    /// another recompiles. One its scene no longer declares stays, like a
    /// wire into a missing input.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub picks: BTreeMap<SlotId, SceneId>,
}

impl SceneNode {
    /// Placing `scene`, no scene picked yet.
    pub fn new(scene: SceneId) -> Self {
        Self {
            scene,
            picks: BTreeMap::new(),
        }
    }
}

/// Which pin of a UiNode: its side and its path. In `GraphNode::split_pins`,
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
    /// The slot's label, then the members leading to it: `Transform.position`.
    pub label: String,
    /// Drawn with its members' pins under it - see [`PinAddress`].
    pub is_split: bool,
}

impl GraphNode {
    /// `id` is what separates two placements of one scene - it becomes the
    /// instance label, which is the variable-ID scope.
    pub fn new(scenes: &CallableScenes, authored: AuthoredNode, id: NodeId) -> Self {
        let mut node = Self::without_interface(authored, BTreeMap::new(), BTreeSet::new());
        node.refresh_from_scene(scenes, id);
        node
    }

    /// For the projection, which reads its interface later.
    pub(super) fn without_interface(
        authored: AuthoredNode,
        pin_values: BTreeMap<InputId, Value>,
        split_pins: BTreeSet<PinAddress>,
    ) -> Self {
        Self {
            authored,
            pin_values,
            split_pins,
            interface: None,
            bound_types: BoundTypes::default(),
            inputs_reading_rows: BTreeSet::new(),
            instance_label: String::new(),
        }
    }

    /// Reads its interface and instance label again, from the scene it
    /// places as `scenes` now holds it.
    pub(super) fn refresh_from_scene(&mut self, scenes: &CallableScenes, id: NodeId) {
        self.instance_label = format!("{} #{}", self.name(scenes), id);
        self.interface = scenes.interface(self.scene()).cloned();
    }

    /// What the UiNode is called: its scene's name.
    pub fn name(&self, scenes: &CallableScenes) -> String {
        match &self.authored {
            AuthoredNode::Scene(node) => scenes.name(node.scene).unwrap_or("(missing)").to_owned(),
        }
    }

    pub fn instance_label(&self) -> &str {
        &self.instance_label
    }

    pub fn authored(&self) -> &AuthoredNode {
        &self.authored
    }

    /// The value set on `input`; `None` when it is at its default.
    pub fn pin_value(&self, input: InputId) -> Option<&Value> {
        self.pin_values.get(&input)
    }

    pub fn pin_values(&self) -> &BTreeMap<InputId, Value> {
        &self.pin_values
    }

    pub fn split_pins(&self) -> &BTreeSet<PinAddress> {
        &self.split_pins
    }

    /// The value `pin` takes: the one set on it, or its default. A value that
    /// no longer fits the pin - its shader changed the pin's type since it
    /// was set - comes back as the error, and the pin takes its default.
    pub fn pin_value_or_default<'a>(
        &'a self,
        pin: &InputSlot,
        metadata: &ValueMetadata,
    ) -> (Cow<'a, Value>, Option<Error>) {
        match self.pin_value(input_id(pin.contract.id.as_str())) {
            Some(value) if pin_takes(pin, value) => (Cow::Borrowed(value), None),
            Some(value) => (
                Cow::Owned(metadata.default_value()),
                Some(
                    user_error!(
                        "the value set on pin \"{}\" is a {}, but the pin now takes a {}",
                        pin.label(),
                        DataType::of_value(value),
                        pin.contract.slot_type()
                    )
                    .fix("set the value again, or reset it to its default"),
                ),
            ),
            None => (Cow::Owned(metadata.default_value()), None),
        }
    }

    /// The variable the compiled graph reads `pin` through while nothing is
    /// wired into it - the id `compiler::plug_inputs` declares it under.
    pub fn unwired_pin_variable(&self, pin: &InputSlot) -> VariableId {
        variable_id_of_unwired_pin(&self.instance_label, pin.label(), pin.contract.id.as_str())
    }

    /// The project's scenes it runs: see [`AuthoredNode::scenes`].
    pub fn scenes(&self) -> Vec<SceneId> {
        self.authored.scenes()
    }

    /// The scene it places.
    pub fn scene(&self) -> SceneId {
        match &self.authored {
            AuthoredNode::Scene(node) => node.scene,
        }
    }

    /// The scene picked for each function slot of its scene.
    pub fn picks(&self) -> &BTreeMap<SlotId, SceneId> {
        match &self.authored {
            AuthoredNode::Scene(node) => &node.picks,
        }
    }

    /// The function slots of its scene, each taking a scene picked for it;
    /// none while its interface is unknown.
    pub fn function_slots(&self) -> impl Iterator<Item = &FunctionSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.functions.iter())
    }

    /// The types its scene's generic inputs are bound to: what a scene
    /// picked for a function slot is checked against.
    pub fn bound_types(&self) -> &BoundTypes {
        &self.bound_types
    }

    /// Its scene's input with this id - see [`input_id`].
    pub fn scene_input(&self, input: InputId) -> Option<&InputSlot> {
        self.scene_inputs()
            .find(|slot| input_id(slot.contract.id.as_str()) == input)
    }

    /// The inputs of its scene that it draws, in declaration order. Not the
    /// ones playing an inherited role, which the compiled graph forwards to
    /// its caller.
    // TODO(Slots) draw them dimmed, filled from the level above until the user
    // overrides one (the plan's editor step).
    pub fn scene_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.inputs.iter())
            .filter(|slot| !slot.contract.role.as_ref().is_some_and(Role::is_inherited))
    }

    /// The outputs of its scene; none while its interface is unknown.
    pub fn scene_outputs(&self) -> impl Iterator<Item = &OutputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.outputs.iter())
    }

    /// The input pins to draw and wire: [`Self::scene_inputs`], each split
    /// one followed by its members' pins, a generic one of the type it is
    /// bound to.
    pub fn input_pins(&self) -> Vec<Pin<InputId>> {
        let slots = self.scene_inputs().map(|slot| {
            let contract = &slot.contract;
            let slot_type = self
                .bound_types
                .type_of(&contract.id)
                .cloned()
                .unwrap_or_else(|| contract.slot_type());
            (&contract.id, slot.label(), slot_type)
        });
        self.pins_of(Side::Input, slots, |path| input_id(&path.to_string()))
    }

    /// Whether its input `input` reads one row at a time of what is wired
    /// into it: the wire applies the UiNode to every row.
    pub fn reads_rows(&self, input: InputId) -> bool {
        self.inputs_reading_rows.contains(&input)
    }

    /// The output pins to draw and wire, as [`Self::input_pins`]: one the
    /// same as a bound input of that input's type, and each a column, one
    /// value per row, while the UiNode is applied to every row.
    pub fn output_pins(&self) -> Vec<Pin<OutputId>> {
        let slots = self.scene_outputs().map(|slot| {
            let contract = &slot.contract;
            let bound = match &contract.content {
                OutputContent::SameAs(same_as) => self.bound_types.type_of(&same_as.input),
                OutputContent::Simple(_) | OutputContent::Bundle(_) => None,
            };
            let slot_type = bound.cloned().unwrap_or_else(|| contract.slot_type());
            let slot_type = match slot_type {
                SlotType::Simple(single)
                    if single.shape() == Shape::Single && !self.inputs_reading_rows.is_empty() =>
                {
                    SlotType::Simple(single.in_shape(Shape::Buffer))
                }
                slot_type => slot_type,
            };
            (&contract.id, slot.label(), slot_type)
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
        slots: impl Iterator<Item = (&'a SlotId, &'a str, SlotType)>,
        id_of: impl Fn(&SlotPath) -> Id + Copy,
    ) -> Vec<Pin<Id>> {
        let mut pins = Vec::new();
        for (id, label, slot_type) in slots {
            self.push_pins(
                PinAddress {
                    side,
                    path: SlotPath::of_slot(id.clone()),
                },
                label.to_owned(),
                slot_type,
                id_of,
                &mut pins,
            );
        }
        pins
    }

    /// The pin at `address`, then its members' when it is split, depth first.
    fn push_pins<Id>(
        &self,
        address: PinAddress,
        label: String,
        slot_type: SlotType,
        id_of: impl Fn(&SlotPath) -> Id + Copy,
        pins: &mut Vec<Pin<Id>>,
    ) {
        let members = match &slot_type {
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
            slot_type,
            label: label.clone(),
            is_split: !members.is_empty(),
        });
        for (id, member_type) in members {
            let member = PinAddress {
                side: address.side,
                path: address.path.then(&id),
            };
            let member_label = format!("{label}.{id}");
            self.push_pins(member, member_label, member_type, id_of, pins);
        }
    }

    /// The pin an image wire plugs into - see [`primary_image_input_of`].
    pub fn primary_image_input(&self) -> Option<InputId> {
        primary_image_input_of(self.interface.as_deref()?)
    }

    /// The pin an image wire leaves from. `None` for a UiNode producing no
    /// image.
    pub fn image_output(&self) -> Option<OutputId> {
        image_output_of(self.interface.as_deref()?)
    }
}

fn find_pin_type<Id>(pins: Vec<Pin<Id>>, path: &SlotPath) -> Option<SlotType> {
    pins.into_iter()
        .find(|pin| &pin.path == path)
        .map(|pin| pin.slot_type)
}

/// A pin is identified by nothing but its name, so its id is a stable hash of
/// that: reordering a shader's inputs moves no wires, and the hash is FNV-1a,
/// as `VariableId` uses, so it is the same across Rust versions and across a
/// save and a load. Renaming a pin does break its wires - there is no
/// information to do better with. See `176-ISF Pin Identity.md`.
pub fn input_id(name: &str) -> InputId {
    InputId(utils::stable_hash(name))
}

/// An output pin's id, by the same rule as [`input_id`].
pub fn output_id(name: &str) -> OutputId {
    OutputId(utils::stable_hash(name))
}

/// Where a wire dropped on a UiNode *about to be placed* would land, for the
/// `interface` of the scene it would place. A placed one answers for itself -
/// see [`GraphNode::primary_image_input`].
///
/// The input its archetype modifies (an effect's input, a transition's
/// "from"), else its first image input: a post-process's image is what a wire
/// carries, and it is not always declared first. `None` for a UiNode that takes
/// no image.
pub fn primary_image_input_of(interface: &Interface) -> Option<InputId> {
    interface
        .input_playing(ArchetypePart::ModifierInput)
        .or_else(|| interface.input_playing(ArchetypePart::TransitionFrom))
        .filter(|pin| pin.contract.slot_type().is_image())
        .or_else(|| {
            interface
                .inputs
                .iter()
                .find(|pin| pin.contract.slot_type().is_image())
        })
        .map(|pin| input_id(pin.contract.id.as_str()))
}

/// The pin an image wire would leave a UiNode placing a scene of `interface`
/// by - see [`primary_image_input_of`].
pub fn image_output_of(interface: &Interface) -> Option<OutputId> {
    interface
        .outputs
        .iter()
        .find(|output| output.contract.slot_type().is_image())
        .map(|output| output_id(output.contract.id.as_str()))
}

/// Whether `value` is exactly of `pin`'s type: no subtype, no conversion.
pub fn pin_takes(pin: &InputSlot, value: &Value) -> bool {
    DataType::of_value(value).as_slot() == Some(&pin.contract.slot_type())
}
