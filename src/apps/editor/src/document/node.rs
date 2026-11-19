//! A node the user placed - what they authored and the pins of the scene it
//! places - and the pin ids and helpers the commands place nodes with.
//!
//! A *slot* is one of the scene's inputs or outputs; a *pin* is what the
//! canvas draws and wires: a slot, or a member of a Bundle slot the user
//! split, drawn under it (`SplitPin`).

use super::{NodeId, SceneId};
use compiler::variable_id_of_unwired_pin;
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::CallableScenes;
use slots::prelude::{Value, ValueMetadata};
use slots::{ArchetypePart, InputSlot, Interface, OutputSlot, Role, Side, SlotPath, SlotType};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, user_error};
use variables::prelude::VariableId;

/// A node the user placed: what they authored on it, and the slots of the
/// scene it places, drawn as its pins.
#[derive(Clone, Debug)]
pub struct GraphNode {
    pub(super) authored: AuthoredNode,
    /// The values the user set on the node's value pins, keyed by input, only
    /// where they differ from the pin's default. Beside `authored` rather than
    /// in it: setting one changes nothing the node compiles to, so it never
    /// recompiles. The blackboard is filled from these, see
    /// `210-Authored and Live Values.md`. A value whose pin is gone after a
    /// reload stays, like a wire into a missing input.
    pub(super) pin_values: BTreeMap<InputId, Value>,
    /// The Bundle pins the user split, each drawn with its members' pins
    /// under it. Beside `authored`, in a map of its own in the document, so
    /// two people splitting two pins both keep theirs. A split whose pin is
    /// gone after a reload stays, like a wire into a missing input.
    pub(super) split_pins: BTreeSet<SplitPin>,
    /// The slots of the scene it places. Derived, never edited: taken from
    /// the same `CallableScene` compilation places, so the pins drawn and the
    /// pins compiled cannot disagree. `None` while the scene is missing or
    /// does not load (its source no longer parses), which callers must read
    /// as "nothing known yet" rather than "this node takes nothing".
    /// See `181-Pins Belong to the Node.md`.
    pub(super) interface: Option<Arc<Interface>>,
    /// What separates this node from the other placements of its scene: the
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
    /// The project's scenes it runs.
    pub fn scenes(&self) -> Vec<SceneId> {
        match self {
            AuthoredNode::Scene(node) => vec![node.scene],
        }
    }

    /// The same node, running the scenes `rename` maps its own to: what
    /// moving it to another project does, where the scenes have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        match &mut self {
            AuthoredNode::Scene(node) => node.scene = rename(node.scene),
        }
        self
    }
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneNode {
    pub scene: SceneId,
}

/// A Bundle pin split into its members' pins, drawn under it. A split input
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
pub struct SplitPin {
    pub side: Side,
    /// `transform`, or a member of it: `transform.position`.
    #[schemars(with = "String")]
    pub path: SlotPath,
}

impl SplitPin {
    /// What the document keys it by: `input:transform.position`.
    pub fn key(&self) -> String {
        format!("{}:{}", side_name(self.side), self.path)
    }

    /// What [`Self::key`] wrote.
    pub fn from_key(key: &str) -> Result<Self> {
        let (side, path) = key
            .split_once(':')
            .internal_context("a split pin in the document is not keyed by its side")?;
        let side = [Side::Input, Side::Output]
            .into_iter()
            .find(|candidate| side_name(*candidate) == side)
            .with_internal_context(|| format!("'{side}' is no side of a node"))?;
        Ok(Self {
            side,
            path: SlotPath::parse(path)?,
        })
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Input => "input",
        Side::Output => "output",
    }
}

/// A pin the canvas draws: one of its scene's slots, or a member of one the
/// user split, at any depth, drawn under it.
#[derive(Clone, Debug)]
pub struct Pin {
    pub path: SlotPath,
    pub slot_type: SlotType,
    /// The slot's label, then the members leading to it: `Transform.position`.
    pub label: String,
    /// Drawn with its members' pins under it - see [`SplitPin`].
    pub is_split: bool,
}

impl Pin {
    pub fn input_id(&self) -> InputId {
        input_id(&self.path.to_string())
    }

    pub fn output_id(&self) -> OutputId {
        output_id(&self.path.to_string())
    }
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
        split_pins: BTreeSet<SplitPin>,
    ) -> Self {
        Self {
            authored,
            pin_values,
            split_pins,
            interface: None,
            instance_label: String::new(),
        }
    }

    /// Reads its interface and instance label again, from the scene it
    /// places as `scenes` now holds it.
    pub(super) fn refresh_from_scene(&mut self, scenes: &CallableScenes, id: NodeId) {
        self.instance_label = format!("{} #{}", self.name(scenes), id);
        self.interface = scenes.interface(self.scene()).cloned();
    }

    /// What the node is called: its scene's name.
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

    pub fn split_pins(&self) -> &BTreeSet<SplitPin> {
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

    /// The slot with this id - see [`input_id`].
    pub fn input_slot(&self, input: InputId) -> Option<&InputSlot> {
        self.input_slots()
            .find(|slot| input_id(slot.contract.id.as_str()) == input)
    }

    /// The inputs of its scene that it draws, in declaration order. Not the
    /// ones playing an inherited role, which the compiled graph forwards to
    /// its caller.
    // TODO(Slots) draw them dimmed, filled from the level above until the user
    // overrides one (the plan's editor step).
    pub fn input_slots(&self) -> impl Iterator<Item = &InputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.inputs.iter())
            .filter(|slot| !slot.contract.role.as_ref().is_some_and(Role::is_inherited))
    }

    /// The outputs of its scene; none while its interface is unknown.
    pub fn output_slots(&self) -> impl Iterator<Item = &OutputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.outputs.iter())
    }

    /// The input pins to draw and wire: [`Self::input_slots`], each split one
    /// followed by its members' pins.
    pub fn input_pins(&self) -> Vec<Pin> {
        let slots = self
            .input_slots()
            .map(|slot| (&slot.contract.id, slot.label(), slot.contract.slot_type()));
        self.pins_of(Side::Input, slots)
    }

    /// The output pins to draw and wire, as [`Self::input_pins`].
    pub fn output_pins(&self) -> Vec<Pin> {
        let slots = self
            .output_slots()
            .map(|slot| (&slot.contract.id, slot.label(), slot.contract.slot_type()));
        self.pins_of(Side::Output, slots)
    }

    /// The input pin with this id - see [`Pin::input_id`].
    pub fn input_pin(&self, input: InputId) -> Option<Pin> {
        self.input_pins()
            .into_iter()
            .find(|pin| pin.input_id() == input)
    }

    pub fn output_pin(&self, output: OutputId) -> Option<Pin> {
        self.output_pins()
            .into_iter()
            .find(|pin| pin.output_id() == output)
    }

    /// The pin at `path` on `side`, if it draws one there.
    pub fn pin_at(&self, side: Side, path: &SlotPath) -> Option<Pin> {
        let pins = match side {
            Side::Input => self.input_pins(),
            Side::Output => self.output_pins(),
        };
        pins.into_iter().find(|pin| &pin.path == path)
    }

    fn pins_of<'a>(
        &self,
        side: Side,
        slots: impl Iterator<Item = (&'a slots::SlotId, &'a str, SlotType)>,
    ) -> Vec<Pin> {
        let mut pins = Vec::new();
        for (id, label, slot_type) in slots {
            self.push_pins(
                side,
                SlotPath::of_slot(id.clone()),
                label.to_owned(),
                slot_type,
                &mut pins,
            );
        }
        pins
    }

    /// The pin at `path`, then its members' when it is split, depth first.
    fn push_pins(
        &self,
        side: Side,
        path: SlotPath,
        label: String,
        slot_type: SlotType,
        pins: &mut Vec<Pin>,
    ) {
        let split = SplitPin {
            side,
            path: path.clone(),
        };
        let members = match &slot_type {
            SlotType::Bundle { bundle, optional } if self.split_pins.contains(&split) => bundle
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
            path: path.clone(),
            slot_type,
            label: label.clone(),
            is_split: !members.is_empty(),
        });
        for (id, member_type) in members {
            let member_label = format!("{label}.{id}");
            self.push_pins(side, path.then(&id), member_label, member_type, pins);
        }
    }

    /// The pin an image wire plugs into - see [`primary_image_input_of`].
    pub fn primary_image_input(&self) -> Option<InputId> {
        primary_image_input_of(self.interface.as_deref()?)
    }

    /// The pin an image wire leaves from. `None` for a node producing no image.
    pub fn image_output(&self) -> Option<OutputId> {
        image_output_of(self.interface.as_deref()?)
    }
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

/// Where a wire dropped on a node *about to be placed* would land, for the
/// `interface` of the scene it would place. A placed one answers for itself -
/// see [`GraphNode::primary_image_input`].
///
/// The input its archetype modifies (an effect's input, a transition's
/// "from"), else its first image input: a post-process's image is what a wire
/// carries, and it is not always declared first. `None` for a node that takes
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

/// The pin an image wire would leave a node placing a scene of `interface`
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
