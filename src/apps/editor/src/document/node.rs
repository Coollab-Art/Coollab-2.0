//! A UiNode the user placed - what kind it is, what they authored on it, and
//! its pins: those of the scene it places, or an Input's or Output's own -
//! and the pin ids and helpers the commands place UiNodes with.
//!
//! A *slot* is one of the scene's inputs or outputs; a *pin* is what the
//! canvas draws and wires: a slot, or a member of a Bundle slot the user
//! split, drawn under it (`PinAddress`).

use super::{NodeId, SceneId};
use coollab_formats::inherited_input_name;
pub use coollab_formats::{SceneCall, UiNodeKind};
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::CallableScenes;
use slots::prelude::{Value, ValueMetadata, ValueRef};
use slots::{
    ArchetypePart, BoundTypes, FunctionSlot, InputSlot, Interface, OutputSlot, Placement, Role,
    Side, SlotId, SlotPath, SlotType,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, unsupported_error, user_error};

/// A UiNode the user placed: what kind it is and what they authored on it,
/// and its slots, drawn as its pins. The document's record of what
/// `coollab_formats::ui_graph::UiNode` is to the graph format.
#[derive(Clone, Debug)]
pub struct UiNode {
    pub(super) kind: UiNodeKind,
    /// The values the user set on the UiNode's value pins, keyed by input, only
    /// where they differ from the pin's default. Beside `kind` rather than
    /// in it: setting one changes nothing the UiNode compiles to, so it never
    /// recompiles. The preview's value store is written from these, see
    /// `210-Authored and Live Values.md`. A value whose pin is gone after a
    /// reload stays, like a wire into a missing input.
    pub(super) pin_values: BTreeMap<InputId, Value>,
    /// The Bundle pins the user split, each drawn with its members' pins
    /// under it. Beside `kind`, in a map of its own in the document, so
    /// two people splitting two pins both keep theirs. A split whose pin is
    /// gone after a reload stays, like a wire into a missing input.
    pub(super) split_pins: BTreeSet<PinAddress>,
    /// The slots of the scene it places, or an Input's or Output's own
    /// (`UiNodeKind::own_interface`). Derived, never edited: taken from
    /// the same `CallableScene` compilation places, so the pins drawn and the
    /// pins compiled cannot disagree. `None` while the scene is missing or
    /// does not load (its source no longer parses), which callers must read
    /// as "nothing known yet" rather than "this UiNode takes nothing".
    /// See `181-Pins Belong to the Node.md`.
    pub(super) interface: Option<Arc<Interface>>,
    /// What its scene's interface is where it is placed, from the types
    /// wired into it (`Interface::placement`, which the compile places it
    /// by): its generic inputs bound, its inputs reading one row at a time of
    /// a Table wired into them, and the type of each of its outputs - a
    /// column while it is applied to every row. Its pins show it. Unbound,
    /// its pins showing the types they declare, while it does not place.
    /// Derived by the projection, from the wires shown.
    pub(super) placement: Placement,
    /// What errors and profiles call it: its name and its id. Display only;
    /// what keys its unwired pins' values is its id. Set with `interface`.
    pub(super) instance_label: String,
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
    /// The slot's label, then the members leading to it: `Transform.position`.
    pub label: String,
    pub kind: PinKind,
}

/// What a pin draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinKind {
    /// A slot, or a member of a split one.
    Plain,
    /// A Bundle slot drawn with its members' pins under it - see
    /// [`PinAddress`].
    Split,
    /// A slot playing an inherited role: on Auto unless a wire overrides
    /// it - see [`UiNode::inherited_inputs`].
    Inherited,
}

impl UiNode {
    /// `id` is what separates two placements of one scene - it becomes the
    /// instance label, which is the variable-ID scope.
    pub fn new(scenes: &CallableScenes, kind: UiNodeKind, id: NodeId) -> Self {
        let mut node = Self::without_interface(kind, BTreeMap::new(), BTreeSet::new());
        node.refresh_from_scene(scenes, id);
        node
    }

    /// For the projection, which reads its interface later.
    pub(super) fn without_interface(
        kind: UiNodeKind,
        pin_values: BTreeMap<InputId, Value>,
        split_pins: BTreeSet<PinAddress>,
    ) -> Self {
        Self {
            kind,
            pin_values,
            split_pins,
            interface: None,
            placement: Placement::default(),
            instance_label: String::new(),
        }
    }

    /// Reads its interface and instance label again, from the scene it
    /// places as `scenes` now holds it, or from its own kind. An Input or
    /// Output whose pins cannot be drawn (a Bundle) has none known: the
    /// compile says why.
    pub(super) fn refresh_from_scene(&mut self, scenes: &CallableScenes, id: NodeId) {
        self.instance_label = format!("{} #{}", self.name(scenes), id);
        self.interface = match self.kind.scene() {
            Some(scene) => scenes.interface(scene).cloned(),
            None => self.kind.own_interface().and_then(Result::ok).map(Arc::new),
        };
        self.placement = match &self.interface {
            Some(interface) => interface.unbound_placement(),
            None => Placement::default(),
        };
    }

    /// What the UiNode is called: its scene's name, the label of an Input,
    /// an Output or a Value, or what an inherited input reads.
    pub fn name(&self, scenes: &CallableScenes) -> String {
        match &self.kind {
            UiNodeKind::Scene(call) => scenes.name(call.scene).unwrap_or("(missing)").to_owned(),
            UiNodeKind::Input(input) => input.label.clone(),
            UiNodeKind::InheritedInput(input) => inherited_input_name(&input.role),
            UiNodeKind::Output(output) => output.label.clone(),
            UiNodeKind::Value(value) => value.label.clone(),
        }
    }

    /// The interface of the scene it places, or its own; `None` while it is
    /// missing or does not load.
    pub fn interface(&self) -> Option<&Interface> {
        self.interface.as_deref()
    }

    pub fn instance_label(&self) -> &str {
        &self.instance_label
    }

    pub fn kind(&self) -> &UiNodeKind {
        &self.kind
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

    /// What the compiled graph reads for its input `slot` while nothing is
    /// wired into it - the value set on it, or its default - or, for a Value
    /// or an Input, its own value (`slot` its own pin); and why a value set
    /// no longer fits, when it does not. `None` where nothing is set: an input
    /// only a wire can feed, a member of a split input.
    pub fn authored_value(&self, slot: &SlotPath) -> Option<(Cow<'_, Value>, Option<Error>)> {
        // TODO(Slots) the editor sets no value on a member's pin yet.
        if !slot.member.is_root() {
            return None;
        }
        match &self.kind {
            // TODO(Variables) read through the key of their own pin while how
            // a Value's value and an Input's default are keyed and stored
            // waits for a decision (`coollab_formats::own_ui_node_value_key`).
            UiNodeKind::Value(_) | UiNodeKind::Input(_) => {
                Some((Cow::Owned(self.kind.editing_spec()?.default_value()), None))
            }
            UiNodeKind::Scene(_) => {
                let pin = self.scene_input(input_id(slot.slot.as_str()))?;
                let metadata = pin.editing_spec.as_ref()?;
                Some(self.pin_value_or_default(pin, metadata))
            }
            UiNodeKind::InheritedInput(_) | UiNodeKind::Output(_) => None,
        }
    }

    /// The project's scenes it runs: see [`UiNodeKind::scenes`].
    pub fn scenes(&self) -> Vec<SceneId> {
        self.kind.scenes()
    }

    /// The scene it places; `None` for a UiNode of the graph's own.
    pub fn scene(&self) -> Option<SceneId> {
        self.kind.scene()
    }

    /// The scene picked for each function slot of its scene; none for a
    /// UiNode of the graph's own.
    pub fn picks(&self) -> &BTreeMap<SlotId, SceneId> {
        static NO_PICKS: BTreeMap<SlotId, SceneId> = BTreeMap::new();
        self.kind
            .as_scene_call()
            .map_or(&NO_PICKS, |call| &call.picks)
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
        &self.placement.bound_types
    }

    /// Its scene's input with this id - see [`input_id`].
    pub fn scene_input(&self, input: InputId) -> Option<&InputSlot> {
        self.scene_inputs()
            .find(|slot| input_id(slot.contract.id.as_str()) == input)
    }

    /// The inputs of its scene a value or a wire sets, in declaration
    /// order: not the ones playing an inherited role
    /// ([`Self::inherited_inputs`]).
    pub fn scene_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.positional_inputs())
    }

    /// The inputs of its scene playing an inherited role (its time, its
    /// render size...): drawn dimmed, on Auto - what the graph holding the
    /// UiNode inherits in turn - unless a wire overrides one.
    pub fn inherited_inputs(&self) -> impl Iterator<Item = &InputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.inputs.iter())
            .filter(|input| input.contract.role.as_ref().is_some_and(Role::is_inherited))
    }

    /// The outputs of its scene; none while its interface is unknown.
    pub fn scene_outputs(&self) -> impl Iterator<Item = &OutputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.outputs.iter())
    }

    /// The input pins to draw and wire: [`Self::scene_inputs`], each split
    /// one followed by its members' pins, a generic one of the type it is
    /// bound to, then [`Self::inherited_inputs`].
    pub fn input_pins(&self) -> Vec<Pin<InputId>> {
        let slots = self.scene_inputs().map(|slot| {
            let contract = &slot.contract;
            let slot_type = self
                .placement
                .bound_types
                .type_of(&contract.id)
                .cloned()
                .unwrap_or_else(|| contract.slot_type());
            (&contract.id, slot.label(), slot_type)
        });
        let mut pins = self.pins_of(Side::Input, slots, |path| input_id(&path.to_string()));
        pins.extend(self.inherited_inputs().map(|slot| {
            let contract = &slot.contract;
            let role = contract.role.as_ref().and_then(Role::inherited);
            Pin {
                id: input_id(contract.id.as_str()),
                path: SlotPath::of_slot(contract.id.clone()),
                slot_type: contract.slot_type(),
                label: role.map_or_else(|| slot.label().to_owned(), |role| role.label().to_owned()),
                kind: PinKind::Inherited,
            }
        }));
        pins
    }

    /// Whether its input `input` reads one row at a time of what is wired
    /// into it: the wire applies the UiNode to every row.
    pub fn reads_rows(&self, input: InputId) -> bool {
        self.placement
            .rows_read
            .keys()
            .any(|id| input_id(id.as_str()) == input)
    }

    /// The output pins to draw and wire, as [`Self::input_pins`]: each of
    /// the type its placement gives it, none for an output it gives no type
    /// (an image, applied to every row).
    pub fn output_pins(&self) -> Vec<Pin<OutputId>> {
        let slots = self
            .scene_outputs()
            .zip(&self.placement.output_types)
            .filter_map(|(slot, slot_type)| {
                Some((&slot.contract.id, slot.label(), slot_type.clone()?))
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
            kind: match members.is_empty() {
                true => PinKind::Plain,
                false => PinKind::Split,
            },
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
/// so it is the same across Rust versions and across a save and a load. Renaming a pin does break its wires - there is no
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
/// see [`UiNode::primary_image_input`].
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

/// `spec`, its default `value`: what a Value UiNode gives, or an Input's
/// default. A user error when `value` is of another type than `spec`
/// edits.
// TODO(Slots) every type, once step 7's `EditingSpec` holds the default
// apart from how the value is edited.
pub fn spec_with_default(spec: &ValueMetadata, value: &Value) -> Result<ValueMetadata> {
    let mut spec = spec.clone();
    match (&mut spec, value) {
        (ValueMetadata::Number(spec), Value::Number(value)) => spec.default = value.0,
        (ValueMetadata::Integer(spec), Value::Integer(value)) => spec.default = value.0,
        (ValueMetadata::Normalized(spec), Value::Normalized(value)) => spec.default = value.0,
        (ValueMetadata::Bool(spec), Value::Bool(value)) => spec.default = value.0,
        (ValueMetadata::Text(spec), Value::Text(value)) => spec.default = value.0.clone(),
        (ValueMetadata::Color(spec), Value::Color(value)) => spec.default = *value,
        (ValueMetadata::SdrColor(spec), Value::SdrColor(value)) => spec.default = value.0,
        (ValueMetadata::Vector2(spec), Value::Vector2(value)) => spec.default = value.0,
        // Every other pair alike: a type not set this way yet, or a value
        // of another type.
        (spec, value) => {
            let (takes, given) = (spec.variant_name(), ValueRef::from(value).variant_name());
            return Err(match takes == given {
                true => unsupported_error!("setting the value of a {takes} node"),
                false => {
                    user_error!("it takes a {takes}, not a {given}").fix(format!("give a {takes}"))
                }
            });
        }
    }
    Ok(spec)
}
