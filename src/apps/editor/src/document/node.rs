//! A node the user placed - what they authored and the pins of the scene it
//! places - and the pin ids and helpers the commands place nodes with.

use super::{NodeId, SceneId};
use compiler::Signature;
use compiler::pin::{InputPinView, OutputPinSpec};
use compiler::variable_id_of_unwired_pin;
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use scene_format::CallableScenes;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use utils::{Error, user_error};
use values::prelude::{Value, ValueMetadata};
use variables::prelude::VariableId;

/// A node the user placed: what they authored on it, and the pins of the
/// scene it places.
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
    /// The pins of the scene it places. Derived, never edited: taken from
    /// the same `CallableScene` compilation places, so the pins drawn and the
    /// pins compiled cannot disagree. `None` while the scene is missing or
    /// does not load (its source no longer parses), which callers must read
    /// as "nothing known yet" rather than "this node takes nothing".
    /// See `181-Pins Belong to the Node.md`.
    pub(super) signature: Option<Arc<Signature>>,
    /// What separates this node from the other placements of its scene: the
    /// variable-ID scope of its unwired pins. Set with `signature`.
    pub(super) instance_label: String,
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AuthoredNode {
    /// Runs a scene of the project: a copy of a library entry, for now.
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
        let mut node = Self::without_signature(authored, BTreeMap::new());
        node.refresh_from_scene(scenes, id);
        node
    }

    /// For the projection, which reads its signature later.
    pub(super) fn without_signature(
        authored: AuthoredNode,
        pin_values: BTreeMap<InputId, Value>,
    ) -> Self {
        Self {
            authored,
            pin_values,
            signature: None,
            instance_label: String::new(),
        }
    }

    /// Reads its signature and instance label again, from the scene it
    /// places as `scenes` now holds it.
    pub(super) fn refresh_from_scene(&mut self, scenes: &CallableScenes, id: NodeId) {
        self.instance_label = format!("{} #{}", self.name(scenes), id);
        self.signature = scenes
            .get(self.scene())
            .and_then(|scene| scene.signature().cloned())
            .ok();
    }

    /// What the node is called: its scene's name.
    pub fn name(&self, scenes: &CallableScenes) -> String {
        match &self.authored {
            AuthoredNode::Scene(node) => scenes
                .name(node.scene)
                .unwrap_or("(missing)")
                .to_owned(),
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
        pin: &dyn InputPinView,
        metadata: &ValueMetadata,
    ) -> (Cow<'a, Value>, Option<Error>) {
        match self.pin_value(input_id(pin.name())) {
            Some(value) if DataType::of_value(value) == pin.data_type() => {
                (Cow::Borrowed(value), None)
            }
            Some(value) => (
                Cow::Owned(metadata.default_value()),
                Some(
                    user_error!(
                        "the value set on pin \"{}\" is a {:?}, but the pin now takes a {:?}",
                        pin.label(),
                        DataType::of_value(value),
                        pin.data_type()
                    )
                    .fix("set the value again, or reset it to its default"),
                ),
            ),
            None => (Cow::Owned(metadata.default_value()), None),
        }
    }

    /// The variable the compiled graph reads `pin` through while nothing is
    /// wired into it - the id `compiler::plug_inputs` declares it under.
    pub fn unwired_pin_variable(&self, pin: &dyn InputPinView) -> VariableId {
        variable_id_of_unwired_pin(&self.instance_label, pin.label(), pin.name())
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
    pub fn input_pin(&self, input: InputId) -> Option<&dyn InputPinView> {
        self.input_pins()
            .into_iter()
            .find(|pin| input_id(pin.name()) == input)
    }

    /// The pins to draw and wire, in declaration order.
    pub fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.signature
            .iter()
            .flat_map(|signature| signature.inputs.iter())
            .map(|pin| pin as &dyn InputPinView)
            .collect()
    }

    pub fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        self.signature
            .iter()
            .map(|signature| signature.output.clone())
            .collect()
    }

    /// The pin an image wire plugs into - see [`first_image_input_of_signature`].
    pub fn first_image_input(&self) -> Option<InputId> {
        first_image_input_of_pins(&self.input_pins())
    }

    /// The pin an image wire leaves from. `None` for a node producing no image.
    pub fn image_output(&self) -> Option<OutputId> {
        image_output_of_specs(&self.output_pin_specs())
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
/// `signature` of the scene it would place. A placed one answers for itself -
/// see [`GraphNode::first_image_input`].
///
/// The first image input rather than the first input at all: a post-process's
/// image is what a wire carries, and it is not always declared first. `None`
/// for a node that takes no image.
pub fn first_image_input_of_signature(signature: &Signature) -> Option<InputId> {
    let pins: Vec<&dyn InputPinView> = signature
        .inputs
        .iter()
        .map(|pin| pin as &dyn InputPinView)
        .collect();
    first_image_input_of_pins(&pins)
}

/// The pin an image wire would leave a node placing a scene of `signature`
/// by - see [`first_image_input_of_signature`].
pub fn image_output_of_signature(signature: &Signature) -> Option<OutputId> {
    image_output_of_specs(std::slice::from_ref(&signature.output))
}

fn first_image_input_of_pins(pins: &[&dyn InputPinView]) -> Option<InputId> {
    pins.iter()
        .find(|pin| pin.data_type() == DataType::Image)
        .map(|pin| input_id(pin.name()))
}

fn image_output_of_specs(specs: &[OutputPinSpec]) -> Option<OutputId> {
    specs
        .iter()
        .find(|spec| spec.data_type == DataType::Image)
        .map(|spec| output_id(&spec.name))
}
