//! A node the user placed - what they authored and the pins of the scene it
//! places - and the pin ids and helpers the commands place nodes with.

use super::{NodeId, SceneId};
use compiler::variable_id_of_unwired_pin;
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::CallableScenes;
use slots::prelude::{Value, ValueMetadata};
use slots::{ArchetypePart, InputSlot, Interface, OutputSlot, RoleScope};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use utils::{Error, user_error};
use variables::prelude::VariableId;

/// A node the user placed: what they authored on it, and the pins of the
/// scene it places. A pin is the editor's word for one of the scene's slots:
/// the pin accessors hand out `InputSlot`s and `OutputSlot`s.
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

impl GraphNode {
    /// `id` is what separates two placements of one scene - it becomes the
    /// instance label, which is the variable-ID scope.
    pub fn new(scenes: &CallableScenes, authored: AuthoredNode, id: NodeId) -> Self {
        let mut node = Self::without_interface(authored, BTreeMap::new());
        node.refresh_from_scene(scenes, id);
        node
    }

    /// For the projection, which reads its interface later.
    pub(super) fn without_interface(
        authored: AuthoredNode,
        pin_values: BTreeMap<InputId, Value>,
    ) -> Self {
        Self {
            authored,
            pin_values,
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
                        pin.contract.slot_type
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

    /// The pin with this id - see [`input_id`].
    pub fn input_pin(&self, input: InputId) -> Option<&InputSlot> {
        self.input_pins()
            .find(|pin| input_id(pin.contract.id.as_str()) == input)
    }

    /// The pins to draw and wire, in declaration order. Not the ones playing
    /// an inherited role, which the compiled graph forwards to its caller.
    // TODO(Slots) draw them dimmed, filled from the level above until the user
    // overrides one (the plan's editor step).
    pub fn input_pins(&self) -> impl Iterator<Item = &InputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.inputs.iter())
            .filter(|pin| {
                !pin.contract
                    .role
                    .as_ref()
                    .is_some_and(|role| role.scope() == RoleScope::Inherited)
            })
    }

    /// The pins it outputs; none while its interface is unknown.
    pub fn output_pins(&self) -> impl Iterator<Item = &OutputSlot> {
        self.interface
            .iter()
            .flat_map(|interface| interface.outputs.iter())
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
        .filter(|pin| pin.contract.slot_type.is_image())
        .or_else(|| {
            interface
                .inputs
                .iter()
                .find(|pin| pin.contract.slot_type.is_image())
        })
        .map(|pin| input_id(pin.contract.id.as_str()))
}

/// The pin an image wire would leave a node placing a scene of `interface`
/// by - see [`primary_image_input_of`].
pub fn image_output_of(interface: &Interface) -> Option<OutputId> {
    interface
        .outputs
        .iter()
        .find(|output| output.contract.slot_type.is_image())
        .map(|output| output_id(output.contract.id.as_str()))
}

/// Whether `value` is exactly of `pin`'s type: no subtype, no conversion.
pub fn pin_takes(pin: &InputSlot, value: &Value) -> bool {
    DataType::of_value(value).as_slot() == Some(&pin.contract.slot_type)
}
