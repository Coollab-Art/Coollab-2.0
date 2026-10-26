//! The document the user authors: the node graph, and its translation into
//! the UI-agnostic `UiGraph` that `compiler-frontend` compiles. View state -
//! pan, zoom, selection, what the preview shows - lives in `node_graph`, not
//! here.
//!
//! The graph is private: the only way to change it is an [`Edit`], applied
//! by a command. That is what makes undo, scripting and remote control
//! complete - nothing can slip past them. See the golden rule in
//! `guidelines/editor.md`.

mod edit;
mod store;

pub use edit::Edit;

use compiler::data_graph::{DataNode, ErasedDataNode};
use compiler::pin::{InputPinView, OutputPinSpec};
use compiler_frontend::nodeslib::{
    NodeConfig, NodeDefinition, NodeDefinitionId, NodesLibrary, switcher_definition_id,
};
use compiler_frontend::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex, instantiate};
use egui_noodle::{Graph, InputId, OutputId, Wire};
use runtime::operations::prelude::DataType;
use std::hash::{Hash, Hasher};

use crate::node_graph::{ACTIVE_SCENE, SwitcherNode};
use compiler::variable_id_of_unwired_pin;
use loro::{ExportMode, Frontiers, LoroDoc, VersionVector};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use utils::{Error, OptionExt};
use utils::{Result, ResultExt, internal_error, user_error};
use values::prelude::{Value, ValueMetadata};
use variables::prelude::VariableId;

/// Identifies a node for as long as the document exists, across saves and
/// across peers: `site` is drawn at random once per session, `counter` counts
/// up within it, so two sessions - or two people - can never mint the same
/// id. Never recycled. Minted by [`NodeIdMinter`], never by the graph. See
/// `196-Node and Wire Identity.md` in `egui-noodle` for why identity is the
/// application's.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub struct NodeId {
    site: u64,
    counter: u64,
}

impl std::fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:x}:{}", self.site, self.counter)
    }
}

/// The inverse of `Display`, which is how the document keys its nodes.
impl std::str::FromStr for NodeId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let parsed = text.split_once(':').and_then(|(site, counter)| {
            Some(Self {
                site: u64::from_str_radix(site, 16).ok()?,
                counter: counter.parse().ok()?,
            })
        });
        parsed.with_internal_context(|| format!("'{text}' is not a node id"))
    }
}

/// Where this session's node ids come from. Session state, not document
/// state: the random `site` is what keeps ids unique across sessions, so the
/// counter can start over every time.
pub struct NodeIdMinter {
    site: u64,
    next_counter: u64,
}

impl NodeIdMinter {
    pub fn new() -> Result<Self> {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes)
            .context("could not draw a random session id for node identities")?;
        Ok(Self {
            site: u64::from_le_bytes(bytes),
            next_counter: 0,
        })
    }

    pub fn mint(&mut self) -> NodeId {
        let id = NodeId {
            site: self.site,
            counter: self.next_counter,
        };
        self.next_counter += 1;
        id
    }
}

/// The truth is a Loro document (`store`), which merges with other peers'
/// and which undo walks back; `graph` is what it projects to, in the form the
/// canvas draws and compilation reads, with each node's instance.
pub struct Document {
    loro: LoroDoc,
    graph: Graph<GraphNode, NodeId>,
    /// Each node as it was last projected, to project only what changed.
    projected: BTreeMap<NodeId, serde_json::Value>,
    /// The nodes an edit built, instance included, for the projection to
    /// take rather than leave uninstantiated until the next reconcile.
    built: BTreeMap<NodeId, GraphNode>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self::of(LoroDoc::new())
    }

    fn of(loro: LoroDoc) -> Self {
        Self {
            loro,
            graph: Graph::new(),
            projected: BTreeMap::new(),
            built: BTreeMap::new(),
        }
    }

    /// Read-only. Every change goes through an [`Edit`].
    pub fn graph(&self) -> &Graph<GraphNode, NodeId> {
        &self.graph
    }

    pub(crate) fn loro(&self) -> &LoroDoc {
        &self.loro
    }

    /// The document a project file holds.
    pub fn from_loro(loro: LoroDoc) -> Result<Self> {
        let mut document = Self::of(loro);
        document.project()?;
        Ok(document)
    }

    /// Everything the document holds, and the version it is at.
    pub(crate) fn snapshot(&self) -> Result<(Vec<u8>, VersionVector)> {
        let snapshot = self
            .loro
            .export(ExportMode::Snapshot)
            .internal_context("could not export the document")?;
        Ok((snapshot, self.loro.oplog_vv()))
    }

    /// The changes made since `version`, and the version they bring it to.
    /// `None` when there are none.
    pub(crate) fn changes_since(
        &self,
        version: &VersionVector,
    ) -> Result<Option<(Vec<u8>, VersionVector)>> {
        let current = self.loro.oplog_vv();
        if current == *version {
            return Ok(None);
        }
        let changes = self
            .loro
            .export(ExportMode::updates(version))
            .internal_context("could not export the document's changes")?;
        Ok(Some((changes, current)))
    }

    /// Everything the document holds, as an update another peer imports.
    #[cfg(test)]
    pub(crate) fn export(&self) -> Vec<u8> {
        self.loro.export(ExportMode::all_updates()).unwrap()
    }

    /// Merges another peer's update in.
    #[cfg(test)]
    pub(crate) fn import(&mut self, update: &[u8]) -> Result<()> {
        self.loro
            .import(update)
            .internal_context("could not merge a peer's changes")?;
        self.project()?;
        Ok(())
    }

    /// Commits what the edits since the last commit wrote, under `origin`
    /// when they must stay off the undo stack.
    pub(crate) fn commit(&self, origin: Option<&str>) {
        if let Some(origin) = origin {
            self.loro.set_next_commit_origin(origin);
        }
        self.loro.commit();
    }

    /// Takes the document back to `version`, for a command that failed
    /// part-way, under an `origin` that keeps it off the undo stack.
    pub(crate) fn revert_to(&mut self, version: &Frontiers, origin: &str) -> Result<()> {
        self.commit(Some(origin));
        self.loro
            .revert_to(version)
            .internal_context("could not take back a command that failed")?;
        self.commit(Some(origin));
        self.project()?;
        Ok(())
    }

    /// What an undo or a redo leaves to do once Loro has run it: keep the
    /// changes of others it reverted, under an `origin` that keeps that off
    /// the undo stack, then project. `before` is the version before it.
    /// Returns the nodes it touched.
    pub(crate) fn finish_undo(
        &mut self,
        before: &Frontiers,
        origin: &str,
    ) -> Result<BTreeSet<NodeId>> {
        store::keep_others_changes(&self.loro, before)?;
        self.commit(Some(origin));
        self.project()
    }

    /// Brings `graph` in line with the Loro document, changing only what
    /// differs so its revisions only move for a real change. A node whose
    /// authored part changed loses its instance, unless an edit built it -
    /// `reconcile_with_library` instantiates the rest. Returns the nodes
    /// whose state changed or whose wires did.
    fn project(&mut self) -> Result<BTreeSet<NodeId>> {
        let mut touched = BTreeSet::new();
        let mut built = std::mem::take(&mut self.built);
        let stored = store::nodes(&self.loro)?;

        let gone: Vec<NodeId> = self
            .graph
            .nodes()
            .map(|(id, _)| id)
            .filter(|id| !stored.contains_key(id))
            .collect();
        for id in gone {
            self.graph.remove_node(id);
            self.projected.remove(&id);
        }

        for (id, raw) in stored {
            if self.projected.get(&id) == Some(&raw) {
                continue;
            }
            touched.insert(id);
            let node = store::parse_node(raw.clone())?;
            self.projected.insert(id, raw);
            let instance = match built.remove(&id) {
                Some(built) if built.authored == node.authored => built.instance,
                _ => None,
            };
            match self.graph.node_mut(id) {
                Some(existing) => {
                    if existing.payload.authored != node.authored {
                        existing.payload.authored = node.authored;
                        existing.payload.instance = instance;
                    }
                    existing.payload.pin_values = node.pin_values;
                    if existing.pos != node.pos {
                        self.graph.set_pos(id, node.pos);
                    }
                }
                None => {
                    let payload = GraphNode {
                        authored: node.authored,
                        pin_values: node.pin_values,
                        instance,
                    };
                    self.graph
                        .add_node(id, payload, node.pos)
                        .map_err(|_| internal_error!("node {id} was projected twice"))?;
                }
            }
        }

        touched.extend(self.project_wires()?);
        Ok(touched)
    }

    /// Shows the wires the document holds, less those whose nodes are gone
    /// (one deleted by a teammate while another wired it) and those into an
    /// input the node no longer declares - kept in the document, so they
    /// come back with their input. A node not instantiated yet keeps its
    /// wires: nothing is known about its inputs. Returns the nodes at the
    /// ends of the wires that changed.
    fn project_wires(&mut self) -> Result<BTreeSet<NodeId>> {
        let shown: BTreeSet<Wire<NodeId>> = store::wires(&self.loro)?
            .into_iter()
            .filter(|wire| {
                let Some(to) = self.graph.node(wire.to.node) else {
                    return false;
                };
                self.graph.contains(wire.from.node)
                    && (to.payload.instance.is_none()
                        || to.payload.input_pin(wire.to.input).is_some())
            })
            .collect();
        let current: BTreeSet<Wire<NodeId>> = self.graph.wires().iter().copied().collect();
        let mut touched = BTreeSet::new();
        for wire in current.difference(&shown) {
            self.graph.disconnect(*wire);
            touched.extend([wire.from.node, wire.to.node]);
        }
        for wire in shown.difference(&current) {
            self.graph
                .connect(*wire)
                .map_err(|_| internal_error!("a wire was projected onto a missing node"))?;
            touched.extend([wire.from.node, wire.to.node]);
        }
        Ok(touched)
    }

    /// What the compiled graph depends on in the nodes' *payloads*, which
    /// `Graph` cannot track for us: it hands out `&mut` to a payload it knows
    /// nothing about.
    ///
    /// A hash rather than a revision counter because it must cover *less* than
    /// every node edit: what was authored, not the pin values, which are
    /// blackboard variables the runtime reads - changing one must not
    /// recompile, or switching a switcher's scene would build a fresh
    /// `OpSwitcher` and discard the crossfade it had just started.
    pub fn compilation_payload_key(&self) -> u64 {
        // A within-session comparison, never stored, so a hasher that is not
        // stable across Rust versions is fine here - unlike `VariableId`'s.
        let mut hasher = std::hash::DefaultHasher::new();
        for (id, node) in self.graph.nodes() {
            id.hash(&mut hasher);
            node.payload.authored().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// The graph upstream of `root`, in the UI-agnostic form `compiler-frontend`
    /// compiles.
    /// Also the node each `UiNodeIndex` stands for, so an error the build
    /// attaches to an index (`AtNode`) finds its node again.
    pub fn to_ui_graph(&self, root: NodeId) -> Result<(UiGraph, Vec<NodeId>)> {
        // Node ids are sparse; `UiGraph` wants dense indices. `ids[index]` is
        // the node at `UiNodeIndex(index)`, whatever order `nodes()` yields.
        let ids: Vec<NodeId> = self.graph.nodes().map(|(id, _)| id).collect();
        let indices: std::collections::BTreeMap<NodeId, UiNodeIndex> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, UiNodeIndex(index)))
            .collect();
        let index_of = |id: NodeId| {
            indices
                .get(&id)
                .copied()
                .internal_context("a wire refers to a node that is not in the graph")
        };

        let ui_nodes = self
            .graph
            .nodes()
            .map(|(id, node)| {
                let definition = node.payload.definition();
                UiNode {
                    instance_label: instance_label(&definition, id),
                    definition,
                    config: node.payload.config(),
                }
            })
            .collect();

        let mut connections = Vec::new();
        for wire in self.graph.wires() {
            let Some(node) = self.graph.node(wire.to.node) else {
                continue;
            };
            // A pin's id is the hash of its name, so the wire finds its input
            // whatever position the shader now declares it at.
            let Some(pin) = node.payload.input_pin(wire.to.input) else {
                continue; // Not instantiated: no input is known yet.
            };
            connections.push(UiConnection {
                from: index_of(wire.from.node)?,
                to: index_of(wire.to.node)?,
                to_input: pin.name().to_owned(),
            });
        }

        Ok((
            UiGraph {
                nodes: ui_nodes,
                connections,
                root: index_of(root)?,
            },
            ids,
        ))
    }

    /// Rebuilds every node's instance against the library, then shows again
    /// exactly the wires that have an input to plug into: an input renamed
    /// or deleted while the graph was open hides its wire, which stays in the
    /// document and comes back with the input. A node whose definition is
    /// *missing* altogether keeps them all: that is a shader mid-reload or
    /// failing to parse.
    ///
    /// Writes nothing to the document: a library reload is not something the
    /// user did. Run it after a reload and after undo/redo alike, since both
    /// hand back nodes not instantiated yet.
    pub fn reconcile_with_library(&mut self, library: &NodesLibrary) -> Result<()> {
        let ids: Vec<NodeId> = self.graph.nodes().map(|(id, _)| id).collect();
        for id in ids {
            if let Some(node) = self.graph.node_mut(id) {
                node.payload.reinstantiate(library, id);
            }
        }
        self.project_wires()?;
        Ok(())
    }
}

/// A node the user placed: what they authored on it, and the node that
/// authoring makes.
#[derive(Clone, Debug)]
pub struct GraphNode {
    authored: AuthoredNode,
    /// The values the user set on the node's value pins, keyed by input, only
    /// where they differ from the pin's default. Beside `authored` rather than
    /// in it: setting one changes nothing the instance is built from, so it
    /// never rebuilds the node. The blackboard is filled from these, see
    /// `210-Authored and Live Values.md`. A value whose pin is gone after a
    /// reload stays, like a wire into a missing input.
    pin_values: BTreeMap<InputId, Value>,
    /// `authored` instantiated - **the only thing here that has pins**, since
    /// a node's pin set can depend on what was authored on it. Derived, never
    /// edited: rebuilt through the same `instantiate` compilation uses, so the
    /// pins drawn and the pins compiled cannot disagree. `None` while the
    /// definition is missing, which callers must read as "nothing known yet"
    /// rather than "this node takes nothing".
    /// See `181-Pins Belong to the Node.md`.
    instance: Option<Box<dyn ErasedDataNode>>,
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AuthoredNode {
    /// An ISF node resolved by `NodeDefinitionId` against the `NodesLibrary`.
    Classical(ClassicalNode),
    /// A row of scene cards. The user clicks one to make it active, and the
    /// switcher crossfades to it. See [[Image Switcher (Launchpad Node)]].
    Switcher(SwitcherNode),
    // Future: Gradient, ImagePreview, ScriptBlock, ...
}

#[derive(Clone, Debug, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClassicalNode {
    pub definition: NodeDefinitionId,
}

impl GraphNode {
    /// `id` is what separates two instances of one definition - it becomes the
    /// instance label, which is the variable-ID scope.
    pub fn new(library: &NodesLibrary, authored: AuthoredNode, id: NodeId) -> Self {
        let mut node = Self {
            authored,
            pin_values: BTreeMap::new(),
            instance: None,
        };
        node.reinstantiate(library, id);
        node
    }

    fn reinstantiate(&mut self, library: &NodesLibrary, id: NodeId) {
        let definition = self.definition();
        self.instance = instantiate(
            library,
            &definition,
            &self.config(),
            &instance_label(&definition, id),
        )
        .ok();
    }

    pub fn authored(&self) -> &AuthoredNode {
        &self.authored
    }

    pub fn switcher(&self) -> Option<&SwitcherNode> {
        match &self.authored {
            AuthoredNode::Classical(_) => None,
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
    pub fn unwired_pin_variable(&self, id: NodeId, pin: &dyn InputPinView) -> VariableId {
        variable_id_of_unwired_pin(
            &instance_label(&self.definition(), id),
            pin.label(),
            pin.name(),
        )
    }

    /// The library entry this node was placed from - a switcher's is the
    /// builtin's, like any other node's is its own.
    pub fn definition(&self) -> NodeDefinitionId {
        match &self.authored {
            AuthoredNode::Classical(classical) => classical.definition.clone(),
            AuthoredNode::Switcher(_) => switcher_definition_id(),
        }
    }

    /// What the user authored beyond wiring pins, in the form
    /// `compiler-frontend` instantiates.
    pub fn config(&self) -> NodeConfig {
        match &self.authored {
            AuthoredNode::Classical(_) => NodeConfig::Plain,
            AuthoredNode::Switcher(switcher) => NodeConfig::Switcher {
                scenes: switcher.scenes(),
                transition: switcher.transition.clone(),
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

/// What placing `definition` puts in the graph. The one place the mapping
/// lives: a node whose definition says it needs structural state authored
/// needs a payload that can hold it, and a command that built `Classical`
/// regardless would give a switcher a payload that can never carry cards.
pub fn new_payload(
    library: &NodesLibrary,
    definition: &NodeDefinitionId,
    id: NodeId,
) -> Result<GraphNode> {
    let config = library
        .find(definition)
        .ok_or_else(|| user_error!("no node named {} in the library", definition.name))?
        .default_config
        .clone();
    let authored = match config {
        NodeConfig::Plain => AuthoredNode::Classical(ClassicalNode {
            definition: definition.clone(),
        }),
        NodeConfig::Switcher { .. } => AuthoredNode::Switcher(SwitcherNode::new()),
    };
    Ok(GraphNode::new(library, authored, id))
}

/// Where a wire dropped on a node *about to be placed* would land. A placed
/// one answers for itself - see [`GraphNode::first_image_input`] - and this is
/// its counterpart for a definition, which has no pins of its own beyond those
/// of the instance placing it would produce.
///
/// The first image input rather than the first input at all: a post-process's
/// image is what a wire carries, and it is not always declared first. `None`
/// for a node that takes no image, and for a definition that is not there.
pub fn first_image_input(library: &NodesLibrary, definition: &NodeDefinitionId) -> Option<InputId> {
    let pins = default_instance(library, definition)?.input_pins();
    first_image_input_of(&pins)
}

/// The pin an image wire would leave a node placed from `definition` by - see
/// [`first_image_input`].
pub fn image_output_of(library: &NodesLibrary, definition: &NodeDefinitionId) -> Option<OutputId> {
    image_output_of_specs(&default_instance(library, definition)?.output_pin_specs())
}

fn default_instance<'a>(
    library: &'a NodesLibrary,
    definition: &NodeDefinitionId,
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

/// Distinguishes two instances of one definition, which would otherwise share
/// a variable-ID scope and fail to compile together. Node ids are never
/// recycled, so the label is stable for as long as the node exists - the
/// wider [[Node Identity]] question is what survives a save and a load.
pub fn instance_label(definition: &NodeDefinitionId, id: NodeId) -> String {
    format!("{} #{}", definition.name, id)
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Shader fixtures and shortcuts shared by the document, node-graph and
    //! command tests.

    use super::*;
    use egui::Pos2;

    /// Declares an audio input *before* the image one, so a translation that
    /// used positions in `meta.INPUTS` would wire the image to the wrong pin:
    /// the compiler declares no pin for an audio input.
    pub const POST_PROCESS_WITH_AUDIO: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "sound", "TYPE": "audio" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    /// Declares a float *before* its image input, so wiring a dropped image
    /// wire to the first pin would land on the float.
    pub const POST_PROCESS_WITH_FLOAT: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "amount", "TYPE": "float" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    /// The same post-process after an edit: the image input moved first and a
    /// new input appeared - the positions of every pin changed.
    pub const POST_PROCESS_REORDERED: &str = r#"/*
{
  "DESCRIPTION": "post process",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "inputImage", "TYPE": "image" },
    { "NAME": "strength", "TYPE": "float" },
    { "NAME": "amount", "TYPE": "float" }
  ]
}
*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }
"#;

    pub const GENERATOR: &str = r#"/*
{
  "DESCRIPTION": "generator",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// The three pin names that make a node a switcher transition.
    pub const TRANSITION: &str = r#"/*
{
  "DESCRIPTION": "crossfade",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "startImage", "TYPE": "image" },
    { "NAME": "endImage", "TYPE": "image" },
    { "NAME": "progress", "TYPE": "float", "DEFAULT": 0.0, "MIN": 0.0, "MAX": 1.0 }
  ]
}
*/
void main() { gl_FragColor = mix(IMG_THIS_PIXEL(startImage), IMG_THIS_PIXEL(endImage), progress); }
"#;

    /// Valid ISF metadata around GLSL that does not compile: the user's
    /// mistake, not a bug of ours.
    pub const BROKEN: &str = r#"/*
{
  "DESCRIPTION": "broken",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = not_declared_anywhere; }
"#;

    pub fn def_id(name: &str) -> NodeDefinitionId {
        NodeDefinitionId {
            tab: "2D".into(),
            category: "Test".into(),
            name: name.into(),
        }
    }

    pub fn library() -> NodesLibrary {
        let mut library = NodesLibrary::new("nodes");
        library
            .add_or_replace_node(&def_id("generator.fs"), GENERATOR.into())
            .unwrap();
        library
            .add_or_replace_node(&def_id("post.fs"), POST_PROCESS_WITH_AUDIO.into())
            .unwrap();
        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_FLOAT.into(),
            )
            .unwrap();
        library
            .add_or_replace_node(&def_id("crossfade.fs"), TRANSITION.into())
            .unwrap();
        library
            .add_or_replace_node(&def_id("broken.fs"), BROKEN.into())
            .unwrap();
        library
    }

    /// A node as a command would build it: instantiated against the library,
    /// under the id it will be placed at.
    pub fn classical(name: &str, id: NodeId) -> GraphNode {
        GraphNode::new(
            &library(),
            AuthoredNode::Classical(ClassicalNode {
                definition: def_id(name),
            }),
            id,
        )
    }

    /// Every fixture below is an ISF, and `DtnIsf` names its output "image".
    pub fn image_output(node: NodeId) -> egui_noodle::OutPin<NodeId> {
        egui_noodle::OutPin {
            node,
            output: output_id("image"),
        }
    }

    pub fn input(node: NodeId, name: &str) -> egui_noodle::InPin<NodeId> {
        egui_noodle::InPin {
            node,
            input: input_id(name),
        }
    }

    /// Adds a node the way a command would, through an edit.
    pub fn place(document: &mut Document, minter: &mut NodeIdMinter, name: &str) -> NodeId {
        let id = minter.mint();
        Edit::AddNode {
            id,
            payload: classical(name, id),
            pos: Pos2::ZERO,
        }
        .apply(document)
        .unwrap();
        id
    }

    pub fn wire(from: NodeId, to: NodeId, input_name: &str) -> Wire<NodeId> {
        Wire {
            from: image_output(from),
            to: input(to, input_name),
        }
    }

    pub fn add_wire(document: &mut Document, wire: Wire<NodeId>) {
        Edit::AddWire(wire).apply(document).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::node_graph::SwitcherCard;

    fn document() -> (Document, NodeIdMinter) {
        (Document::new(), NodeIdMinter::new().unwrap())
    }

    /// `post.fs` declares an audio input and an image one, and the compiler
    /// gives a pin to only the image - so the editor draws only the image.
    #[test]
    fn an_audio_input_declares_no_pin() {
        let (mut document, mut minter) = document();
        let post = place(&mut document, &mut minter, "post.fs");
        let pins = document.graph().node(post).unwrap().payload.input_pins();
        let names: Vec<&str> = pins.iter().map(|pin| pin.name()).collect();
        assert_eq!(names, vec!["inputImage"]);
    }

    /// The pin set follows what the user authored, not what the definition
    /// declares: a switcher's transition brings its own pins with it, and the
    /// editor has only the instance to learn that from.
    #[test]
    fn setting_a_transition_adds_the_pins_it_drives() {
        let (mut document, mut minter) = document();
        let id = minter.mint();
        let pins_of = |document: &Document| {
            document
                .graph()
                .node(id)
                .unwrap()
                .payload
                .input_pins()
                .iter()
                .map(|pin| pin.name().to_owned())
                .collect::<Vec<_>>()
        };

        let mut switcher = SwitcherNode::new();
        switcher
            .cards
            .push(SwitcherCard::new(def_id("generator.fs"), 0));
        Edit::AddNode {
            id,
            payload: GraphNode::new(&library(), AuthoredNode::Switcher(switcher.clone()), id),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        let without = pins_of(&document);

        switcher.transition = Some(def_id("crossfade.fs"));
        Edit::SetPayload {
            id,
            payload: GraphNode::new(&library(), AuthoredNode::Switcher(switcher), id),
        }
        .apply(&mut document)
        .unwrap();
        let with = pins_of(&document);

        assert!(with.len() > without.len());
        for pin in without {
            assert!(with.contains(&pin), "{pin} was lost");
        }
    }

    #[test]
    fn a_wire_translates_to_the_input_it_was_drawn_against() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
        assert_eq!(ui_graph.root, ui_graph.connections[0].to);
    }

    /// The bug the positional translation had: editing a shader so its inputs
    /// change position must leave every wire on the input it was drawn against.
    #[test]
    fn reordering_a_shaders_inputs_leaves_wires_on_their_input() {
        let mut library = library();
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_REORDERED.into(),
            )
            .unwrap();
        document.reconcile_with_library(&library).unwrap();

        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert_eq!(ui_graph.connections.len(), 1);
        assert_eq!(ui_graph.connections[0].to_input, "inputImage");
    }

    /// Hidden rather than rewired to whatever input took its place, and kept:
    /// putting the input back brings the wire back.
    #[test]
    fn a_wire_into_an_input_the_shader_lost_is_hidden_until_it_comes_back() {
        let mut library = library();
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "amount"));

        // `amount` is gone, `inputImage` sits where it used to be.
        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_AUDIO.into(),
            )
            .unwrap();
        document.reconcile_with_library(&library).unwrap();

        assert!(document.graph().wires().is_empty());
        let (ui_graph, _) = document.to_ui_graph(post).unwrap();
        assert!(ui_graph.connections.is_empty());

        library
            .add_or_replace_node(
                &def_id("float_then_image.fs"),
                POST_PROCESS_WITH_FLOAT.into(),
            )
            .unwrap();
        document.reconcile_with_library(&library).unwrap();
        assert_eq!(document.graph().wires().len(), 1);
    }

    /// A shader that fails to parse mid-edit vanishes from the library for a
    /// moment; the user's wires must not vanish with it.
    #[test]
    fn wires_survive_a_definition_going_missing() {
        let (mut document, mut minter) = document();
        let generator = place(&mut document, &mut minter, "generator.fs");
        let post = place(&mut document, &mut minter, "float_then_image.fs");
        add_wire(&mut document, wire(generator, post, "inputImage"));

        document
            .reconcile_with_library(&NodesLibrary::new("nodes"))
            .unwrap();

        assert_eq!(document.graph().wires().len(), 1);
    }

    /// Two instances of one definition must not share a variable-ID scope.
    #[test]
    fn each_placed_node_gets_its_own_instance_label() {
        let (mut document, mut minter) = document();
        place(&mut document, &mut minter, "generator.fs");
        let second = place(&mut document, &mut minter, "generator.fs");

        let (ui_graph, _) = document.to_ui_graph(second).unwrap();
        assert_ne!(
            ui_graph.nodes[0].instance_label,
            ui_graph.nodes[1].instance_label
        );
    }

    /// A switcher reaches the compiler like any other node, carrying the
    /// scenes and transition the user authored on it.
    #[test]
    fn a_switcher_translates_with_its_scenes_and_transition() {
        let (mut document, mut minter) = document();
        let id = minter.mint();
        let mut switcher = SwitcherNode::new();
        switcher
            .cards
            .push(SwitcherCard::new(def_id("generator.fs"), 0));
        switcher.transition = Some(def_id("crossfade.fs"));
        Edit::AddNode {
            id,
            payload: GraphNode::new(&library(), AuthoredNode::Switcher(switcher), id),
            pos: egui::Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();

        let (ui_graph, _) = document.to_ui_graph(id).unwrap();
        assert_eq!(
            ui_graph.nodes[0].config,
            NodeConfig::Switcher {
                scenes: vec![def_id("generator.fs")],
                transition: Some(def_id("crossfade.fs")),
            }
        );
    }

    /// Two sessions must never mint the same id, or a document merged from
    /// both - or a peer's edit - would address the wrong node.
    #[test]
    fn two_minters_never_agree() {
        let (mut first, mut second) = (NodeIdMinter::new().unwrap(), NodeIdMinter::new().unwrap());
        assert_ne!(first.mint(), second.mint());
    }
}
