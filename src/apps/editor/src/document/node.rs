//! A node the user placed - what they authored and the instance it makes -
//! and the pin ids and helpers the commands place nodes with.

use super::{NodeId, ProjectCatalog, SceneId};
use crate::node_graph::{ACTIVE_SCENE, SwitcherNode};
use compiler::data_graph::{DataNode, ErasedDataNode};
use compiler::pin::{InputPinView, OutputPinSpec};
use compiler::variable_id_of_unwired_pin;
use compiler_frontend::nodeslib::{
    LibraryEntryId, NodeConfig, NodeDefinition, NodesLibrary, switcher_definition_id,
};
use compiler_frontend::ui_graph::instantiate;
use egui_noodle::{InputId, OutputId};
use runtime::operations::prelude::DataType;
use std::borrow::Cow;
use std::collections::BTreeMap;
use utils::{Error, user_error};
use values::prelude::{Value, ValueMetadata};
use variables::prelude::VariableId;

/// A node the user placed: what they authored on it, and the node that
/// authoring makes.
#[derive(Clone, Debug)]
pub struct GraphNode {
    pub(super) authored: AuthoredNode,
    /// The values the user set on the node's value pins, keyed by input, only
    /// where they differ from the pin's default. Beside `authored` rather than
    /// in it: setting one changes nothing the instance is built from, so it
    /// never rebuilds the node. The blackboard is filled from these, see
    /// `210-Authored and Live Values.md`. A value whose pin is gone after a
    /// reload stays, like a wire into a missing input.
    pub(super) pin_values: BTreeMap<InputId, Value>,
    /// `authored` instantiated - **the only thing here that has pins**, since
    /// a node's pin set can depend on what was authored on it. Derived, never
    /// edited: rebuilt through the same `instantiate` compilation uses, so the
    /// pins drawn and the pins compiled cannot disagree. `None` while the
    /// definition is missing, which callers must read as "nothing known yet"
    /// rather than "this node takes nothing".
    /// See `181-Pins Belong to the Node.md`.
    pub(super) instance: Option<Box<dyn ErasedDataNode>>,
    /// What separates this node from the other instances of its definition:
    /// the variable-ID scope of what it compiles to. Set with `instance`.
    pub(super) instance_label: String,
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AuthoredNode {
    /// Runs a scene of the project: a copy of a library entry, for now.
    Scene(SceneNode),
    /// A row of scene cards. The user clicks one to make it active, and the
    /// switcher crossfades to it. See [[Image Switcher (Launchpad Node)]].
    Switcher(SwitcherNode),
    // Future: Gradient, ImagePreview, ScriptBlock, ...
}

impl AuthoredNode {
    /// The project's scenes it runs: its own, a switcher's cards and
    /// transition.
    pub fn scenes(&self) -> Vec<SceneId> {
        match self {
            AuthoredNode::Scene(node) => vec![node.scene],
            AuthoredNode::Switcher(switcher) => {
                let mut scenes = switcher.scenes();
                scenes.extend(switcher.transition);
                scenes
            }
        }
    }

    /// The same node, running the scenes `rename` maps its own to: what
    /// moving it to another project does, where the scenes have other ids.
    pub fn with_scenes_renamed(mut self, rename: impl Fn(SceneId) -> SceneId) -> Self {
        match &mut self {
            AuthoredNode::Scene(node) => node.scene = rename(node.scene),
            AuthoredNode::Switcher(switcher) => {
                for card in &mut switcher.cards {
                    card.scene = rename(card.scene);
                }
                switcher.transition = switcher.transition.map(&rename);
            }
        }
        self
    }
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SceneNode {
    pub scene: SceneId,
}

impl GraphNode {
    /// `id` is what separates two instances of one definition - it becomes the
    /// instance label, which is the variable-ID scope.
    pub fn new(catalog: &ProjectCatalog, authored: AuthoredNode, id: NodeId) -> Self {
        let mut node = Self::uninstantiated(authored, BTreeMap::new());
        node.reinstantiate(catalog, id);
        node
    }

    /// For the projection, which instantiates it later.
    pub(super) fn uninstantiated(
        authored: AuthoredNode,
        pin_values: BTreeMap<InputId, Value>,
    ) -> Self {
        Self {
            authored,
            pin_values,
            instance: None,
            instance_label: String::new(),
        }
    }

    pub(super) fn reinstantiate(&mut self, catalog: &ProjectCatalog, id: NodeId) {
        self.instance_label = format!("{} #{}", self.name(catalog), id);
        self.instance = instantiate(catalog, &self.config(), &self.instance_label).ok();
    }

    /// What the node is called: its scene's name, or what it is.
    pub fn name(&self, catalog: &ProjectCatalog) -> String {
        match &self.authored {
            AuthoredNode::Scene(node) => catalog
                .copy(node.scene)
                .map_or_else(|| "(missing)".to_owned(), |copy| copy.name.clone()),
            AuthoredNode::Switcher(_) => switcher_definition_id().name,
        }
    }

    pub fn instance_label(&self) -> &str {
        &self.instance_label
    }

    pub fn authored(&self) -> &AuthoredNode {
        &self.authored
    }

    pub fn switcher(&self) -> Option<&SwitcherNode> {
        match &self.authored {
            AuthoredNode::Scene(_) => None,
            AuthoredNode::Switcher(switcher) => Some(switcher),
        }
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

    /// Which card a switcher shows: the value of its `active_scene` pin. `None`
    /// for a node that is not a switcher, and for a value naming no card,
    /// which `graph.set_pin_value` allows.
    pub fn active_card(&self) -> Option<usize> {
        self.switcher()?;
        let pin = self.input_pin(input_id(ACTIVE_SCENE))?;
        let (value, _) = self.pin_value_or_default(pin, pin.metadata()?);
        match value.as_ref() {
            Value::Int(index) => usize::try_from(index.0).ok(),
            _ => None,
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

    /// What the user authored, in the form `compiler-frontend` instantiates.
    pub fn config(&self) -> NodeConfig<SceneId> {
        match &self.authored {
            AuthoredNode::Scene(node) => NodeConfig::Plain(node.scene),
            AuthoredNode::Switcher(switcher) => NodeConfig::Switcher {
                scenes: switcher.scenes(),
                transition: switcher.transition,
            },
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
        self.instance
            .as_ref()
            .map(|node| node.input_pins())
            .unwrap_or_default()
    }

    pub fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        self.instance
            .as_ref()
            .map(|node| node.output_pin_specs())
            .unwrap_or_default()
    }

    /// The pin an image wire plugs into - see [`first_image_input`].
    pub fn first_image_input(&self) -> Option<InputId> {
        first_image_input_of(&self.input_pins())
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

/// Where a wire dropped on a node *about to be placed* would land. A placed
/// one answers for itself - see [`GraphNode::first_image_input`] - and this is
/// its counterpart for a definition, which has no pins of its own beyond those
/// of the instance placing it would produce.
///
/// The first image input rather than the first input at all: a post-process's
/// image is what a wire carries, and it is not always declared first. `None`
/// for a node that takes no image, and for a definition that is not there.
pub fn first_image_input(library: &NodesLibrary, definition: &LibraryEntryId) -> Option<InputId> {
    let pins = default_instance(library, definition)?.input_pins();
    first_image_input_of(&pins)
}

/// The pin an image wire would leave a node placed from `definition` by - see
/// [`first_image_input`].
pub fn image_output_of(library: &NodesLibrary, definition: &LibraryEntryId) -> Option<OutputId> {
    image_output_of_specs(&default_instance(library, definition)?.output_pin_specs())
}

fn default_instance<'a>(
    library: &'a NodesLibrary,
    definition: &LibraryEntryId,
) -> Option<&'a dyn DataNode> {
    library
        .find(definition)
        .map(NodeDefinition::default_instance)
}

fn first_image_input_of(pins: &[&dyn InputPinView]) -> Option<InputId> {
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
