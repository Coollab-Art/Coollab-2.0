//! The catalog of nodes the user can place, and what placing one produces.
//!
//! A definition holds a **prototype**: a ready-built `DataNode`, not the file it
//! was read from, so nothing downstream of this file knows what an ISF is.
//! Placing a node is cloning it, through `ui_graph::instantiate`.
//!
//! A definition answers no questions about pins. Pins belong to a *node*, and
//! a node's set of them can depend on what the user authored on it, so the
//! only thing that can answer is the instance. What the prototype is good for
//! before an instance exists is being `default_instance` - the node placing
//! this definition would produce. See `181-Pins Belong to the Node.md`.
//!
//! Building a prototype is cheap: `DtnIsf::new` splits the file and parses its
//! JSON header, with no GLSL parse, no naga and no filesystem access. The
//! expensive work is all in `expand_into`, at graph-compile time.
//!
//! See `179-Nodes Library Prototypes.md`.

use compiler::data_graph::{DataNode, ErasedDataNode};
use compiler::ir::DtnSwitcher;
use compiler::isf::DtnIsf;
use runtime::operations::prelude::DataType;
use std::path::{Path, PathBuf};
use utils::{internal_error, user_error};

/// Hierarchical catalog of the node definitions discovered on disk
/// (Tab -> Category -> Node). Hot-reloaded by the editor as files change. Look
/// up a definition with `find(NodeDefinitionId)`.
///
/// One flat list of tabs: how nodes should be grouped for the user (generators,
/// modifiers, transitions, ...) is a question about pin semantics that is not
/// settled, and a split baked in here would be a second place that can disagree
/// with the pins. A menu that wants a subset filters on the prototype's pins.
#[derive(Debug, Clone)]
pub struct NodesLibrary {
    tabs: Vec<Tab>,
    /// Where the node files live. Needed to build a prototype, and held here so
    /// that nothing further down the chain has to be told about it.
    nodes_root: PathBuf,
    /// Bumped by every change to the library, so a consumer can tell a
    /// reload happened by comparing two values rather than being told.
    revision: u64,
}

#[derive(Debug, Clone)]
pub struct Tab {
    pub name: String,
    pub categories: Vec<Category>,
}

#[derive(Debug, Clone)]
pub struct Category {
    pub name: String,
    pub nodes: Vec<NodeDefinition>,
}

/// One placeable node: its identity, an instance of it with nothing authored
/// on it, and what a freshly placed one starts with.
#[derive(Debug, Clone)]
pub struct NodeDefinition {
    pub id: NodeDefinitionId,
    /// What `instantiate` clones, and - see [`default_instance`] - the node a
    /// freshly placed instance is. Private: a caller that reached past
    /// `DataNode` into the concrete type would be back to knowing what an ISF
    /// is.
    ///
    /// [`default_instance`]: NodeDefinition::default_instance
    prototype: Box<dyn ErasedDataNode>,
    /// Also what tells the editor which kind of node this is: a node whose pins
    /// are all there is to it gets `Plain`.
    pub default_config: NodeConfig,
    /// Of the file it was parsed from, so a reload of the same content changes
    /// nothing: an editor saving a file it did not change. `None` for a
    /// builtin.
    content_hash: Option<u64>,
}

/// The structural state a node needs the user to author, beyond wiring its
/// pins. It is the authored state in the document, the discriminator the editor
/// places a node by, and what `ui_graph::instantiate` matches on.
///
// TODO(Editor) one enum doing all three jobs is fine at two variants and will
// not scale: every node type that gains structural state adds a variant to
// three parallel enums at once - this one, the editor's `AuthoredNode`, and its
// per-kind payload. The third job is also the weakest: `AddNode` reads this
// *default value* as a type tag, so two builtins that both default to `Plain`
// while needing different payloads would dispatch wrongly with no compile
// error. See [[Node Identity]].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeConfig {
    Plain,
    /// Which scenes a switcher offers, and what it crossfades with. Not *which*
    /// scene is live: that is a blackboard variable, so that a card, the
    /// inspector and OSC all drive the same thing.
    Switcher {
        scenes: Vec<NodeDefinitionId>,
        transition: Option<NodeDefinitionId>,
    },
}

/// The Switcher builtin's identity - what the editor places, and what it looks
/// a placed one's pins up by.
pub fn switcher_definition_id() -> NodeDefinitionId {
    NodeDefinitionId {
        tab: "Builtin".to_owned(),
        category: "Control".to_owned(),
        name: "Switcher".to_owned(),
    }
}

/// The nodes that are not read off disk. Seeded into every library.
fn builtin_definitions() -> Vec<NodeDefinition> {
    vec![NodeDefinition {
        id: switcher_definition_id(),
        prototype: Box::new(DtnSwitcher::new()),
        default_config: NodeConfig::Switcher {
            scenes: vec![],
            transition: None,
        },
        content_hash: None,
    }]
}

impl NodeDefinition {
    /// Parses a node file's `content` as ISF, building its prototype - the
    /// slow half of a hot-reload, which needs no library and so runs off the
    /// thread that owns it. A file that no longer parses is rejected here
    /// rather than reaching the editor half-built. `nodes_root` is the
    /// library's, which the ISF's relative paths resolve against. Also what
    /// loaded differently from what the file asked for, for the app to show.
    pub fn parse(
        nodes_root: &Path,
        id: &NodeDefinitionId,
        content: &str,
    ) -> utils::Result<(NodeDefinition, Vec<utils::Error>)> {
        let folder = nodes_root.join(&id.tab).join(&id.category);
        let (prototype, warnings) = DtnIsf::new(&folder, content, &id.name)?;
        let definition = NodeDefinition {
            id: id.clone(),
            prototype: Box::new(prototype),
            default_config: NodeConfig::Plain,
            content_hash: Some(utils::stable_hash(content)),
        };
        Ok((definition, warnings))
    }
    /// An instance with nothing authored on it - **the only thing here that
    /// has pins**, and so the answer to every question asked *before* a node
    /// exists: what the menus filter by, where a wire dropped on a menu entry
    /// would land. A node the user has placed answers for itself, since its
    /// pins can depend on what was authored on it.
    ///
    /// It is the prototype because `ui_graph::instantiate` with the default
    /// config does nothing but clone and label it, which
    /// `the_prototype_is_the_default_instance` holds it to. See
    /// `181-Pins Belong to the Node.md`.
    pub fn default_instance(&self) -> &dyn DataNode {
        self.prototype.as_ref()
    }

    /// Makes an image out of nothing - what a switcher's scene must be. A
    /// modifier would apply itself to some default image rather than to the
    /// scene below, which is not what picking a scene means. See
    /// [[Image Switcher (Launchpad Node)]].
    pub fn is_scene(&self) -> bool {
        self.produces_an_image()
            && !self
                .default_instance()
                .input_pins()
                .iter()
                .any(|pin| pin.data_type() == DataType::Image)
    }

    /// Blends two images by a progress - what a switcher's transition must be.
    /// Recognised by pin *name*, the project's existing convention (the ISF
    /// compiler reads the same three), until a pin carries a real role - see
    /// [[Pin Semantic]].
    pub fn is_transition(&self) -> bool {
        let pins = self.default_instance().input_pins();
        let has = |name: &str, data_type: DataType| {
            pins.iter()
                .any(|pin| pin.name() == name && pin.data_type() == data_type)
        };
        self.produces_an_image()
            && has("startImage", DataType::Image)
            && has("endImage", DataType::Image)
            && has("progress", DataType::Float)
    }

    fn produces_an_image(&self) -> bool {
        self.default_instance()
            .output_pin_specs()
            .iter()
            .any(|spec| spec.data_type == DataType::Image)
    }

    /// A fresh node for a graph. `instance_label` distinguishes it from the
    /// other instances of the same definition - it becomes the variable-ID
    /// scope, so two nodes sharing one produce colliding variable IDs; see
    /// [[Node Identity]].
    pub fn instantiate(&self, instance_label: impl Into<String>) -> Box<dyn ErasedDataNode> {
        let mut node = self.prototype.clone();
        node.set_label(instance_label.into());
        node
    }
}

/// Stable identifier for a node definition in the library.
/// Used to look up the definition from instance-side code (e.g. a node placed in
/// a graph) without holding a reference or index that would go stale when the library
/// is mutated (hot-reload, add/remove).
#[derive(
    Debug, Clone, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct NodeDefinitionId {
    pub tab: String,
    pub category: String,
    pub name: String,
}

impl NodeDefinitionId {
    /// Expects the layout `<root>/<tab>/<category>/<name>`.
    pub fn from_path(
        path: &std::path::Path,
        nodes_root_path: &std::path::Path,
    ) -> utils::Result<Self> {
        let relative = path.strip_prefix(nodes_root_path).map_err(|_| {
            internal_error!(
                "Node path '{}' is not inside nodes root '{}'",
                path.display(),
                nodes_root_path.display()
            )
        })?;
        let components: Vec<&str> = relative
            .components()
            .map(|c| c.as_os_str().to_str().unwrap_or(""))
            .collect();
        if components.len() != 3 {
            return Err(user_error!(
                "the node file '{}' is not in a '<tab>/<category>/' folder of the nodes folder",
                relative.display()
            )
            .fix("move it into a category folder, inside a tab folder of the nodes folder"));
        }
        Ok(NodeDefinitionId {
            tab: components[0].into(),
            category: components[1].into(),
            name: components[2].into(), // TODO(Compiler) do we need to remove the extension?
        })
    }
}

// TODO(Web) a browser build embeds the node library or fetches it.
#[allow(clippy::disallowed_methods)]
pub fn read_node_content(path: &std::path::Path) -> utils::Result<String> {
    std::fs::read_to_string(path).map_err(|err| err.into())
}

impl NodesLibrary {
    pub fn new(nodes_root: impl Into<PathBuf>) -> Self {
        let mut library = Self {
            tabs: vec![],
            nodes_root: nodes_root.into(),
            revision: 0,
        };
        // Seeded once: a builtin has no file under `nodes_root`, so nothing a
        // hot-reload does can drop it.
        for definition in builtin_definitions() {
            let id = definition.id.clone();
            get_or_create_tab_mut(&mut library.tabs, &id.tab)
                .get_or_create_category_mut(&id.category)
                .add_or_replace_node(definition);
        }
        library
    }

    pub fn nodes_root(&self) -> &Path {
        &self.nodes_root
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Parse `content` as ISF and insert/update the node at `id`: what
    /// [`NodeDefinition::parse`] then [`Self::add_or_replace_definition`] do,
    /// for a caller with nothing to keep off the thread that owns the library.
    /// Returns the definition's warnings.
    pub fn add_or_replace_node(
        &mut self,
        id: &NodeDefinitionId,
        content: String,
    ) -> utils::Result<Vec<utils::Error>> {
        let (definition, warnings) = NodeDefinition::parse(&self.nodes_root, id, &content)?;
        self.add_or_replace_definition(definition);
        Ok(warnings)
    }

    /// Inserts or replaces the node at `definition.id`. A definition of the
    /// content the library already has changes nothing, not even the
    /// revision.
    pub fn add_or_replace_definition(&mut self, definition: NodeDefinition) {
        if definition.content_hash.is_some()
            && self
                .find(&definition.id)
                .is_some_and(|known| known.content_hash == definition.content_hash)
        {
            return;
        }
        get_or_create_tab_mut(&mut self.tabs, &definition.id.tab)
            .get_or_create_category_mut(&definition.id.category)
            .add_or_replace_node(definition);
        self.revision += 1;
    }

    pub fn remove_node(&mut self, id: &NodeDefinitionId) {
        for tab in &mut self.tabs {
            if tab.name == id.tab {
                for category in &mut tab.categories {
                    if category.name == id.category {
                        category.remove_node(&id.name);
                    }
                }
            }
        }
        self.revision += 1;
    }

    /// Changes whenever a node is added, replaced or removed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Resolve a `NodeDefinitionId` to its definition. Returns `None` if no node
    /// matches (e.g. the library was hot-reloaded and the node was
    /// removed/renamed).
    pub fn find(&self, id: &NodeDefinitionId) -> Option<&NodeDefinition> {
        self.tabs
            .iter()
            .find(|tab| tab.name == id.tab)?
            .categories
            .iter()
            .find(|category| category.name == id.category)?
            .nodes
            .iter()
            .find(|node| node.id.name == id.name)
    }

    /// Every definition, flattened. For a consumer that wants all of them
    /// whatever tab they sit in - the compile-everything test, a search box.
    pub fn definitions(&self) -> impl Iterator<Item = &NodeDefinition> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.categories.iter())
            .flat_map(|category| category.nodes.iter())
    }
}

/// Inserted in name order, so the caller gets the tab back by *searching* for
/// it: sorting moves it, and the one just pushed is not the last one after.
// TODO(Compiler) add a "priority" to tabs and sort according to that
fn get_or_create_tab_mut<'a>(tabs: &'a mut Vec<Tab>, tab_name: &str) -> &'a mut Tab {
    let position = match tabs.binary_search_by(|tab| tab.name.as_str().cmp(tab_name)) {
        Ok(position) => position,
        Err(position) => {
            tabs.insert(position, Tab::new(tab_name.into()));
            position
        }
    };
    &mut tabs[position]
}

impl Tab {
    pub fn new(name: String) -> Self {
        Self {
            name,
            categories: vec![],
        }
    }

    /// Inserted in name order, and found again by searching - see
    /// `get_or_create_tab_mut`.
    // TODO(Compiler) add a "priority" to categories and sort according to that
    fn get_or_create_category_mut(&mut self, category_name: &str) -> &mut Category {
        let position = match self
            .categories
            .binary_search_by(|category| category.name.as_str().cmp(category_name))
        {
            Ok(position) => position,
            Err(position) => {
                self.categories
                    .insert(position, Category::new(category_name.into()));
                position
            }
        };
        &mut self.categories[position]
    }
}

impl Category {
    pub fn new(name: String) -> Self {
        Self {
            name,
            nodes: vec![],
        }
    }

    // TODO(Compiler) add a "priority" to nodes and sort according to that?
    fn add_or_replace_node(&mut self, definition: NodeDefinition) {
        match self
            .nodes
            .binary_search_by(|node| node.id.name.cmp(&definition.id.name))
        {
            Ok(position) => self.nodes[position] = definition,
            Err(position) => self.nodes.insert(position, definition),
        }
    }

    fn remove_node(&mut self, node_name: &str) {
        if let Some(pos) = self.nodes.iter().position(|node| node.id.name == node_name) {
            self.nodes.remove(pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::operations::prelude::DataType;
    use std::path::PathBuf;

    const GENERATOR_ISF: &str = r#"/*
{
  "DESCRIPTION": "test",
  "CATEGORIES": [],
  "INPUTS": []
}
*/
void main() { gl_FragColor = vec4(1.0); }
"#;

    /// Declares an audio input, for which the compiler declares no pin, and an
    /// image one, which it does.
    const POST_PROCESS_ISF: &str = r#"/*
{
  "DESCRIPTION": "modifier",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "sound", "TYPE": "audio" },
    { "NAME": "inputImage", "TYPE": "image" }
  ]
}
*/
void main() { gl_FragColor = vec4(0.0); }
"#;

    const TRANSITION_ISF: &str = r#"/*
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
void main() { gl_FragColor = vec4(0.0); }
"#;

    fn def_id(tab: &str, category: &str, name: &str) -> NodeDefinitionId {
        NodeDefinitionId {
            tab: tab.into(),
            category: category.into(),
            name: name.into(),
        }
    }

    fn library() -> NodesLibrary {
        NodesLibrary::new("nodes")
    }

    /// The prototype's pins *are* the pins the compiler declares, so an input
    /// the compiler gives no pin to is simply absent - there is no second list
    /// filtering it out.
    #[test]
    fn a_definitions_pins_are_the_nodes_pins() {
        let mut lib = library();
        let id = def_id("2D", "Test", "post");
        lib.add_or_replace_node(&id, POST_PROCESS_ISF.into())
            .unwrap();

        let pins = lib.find(&id).unwrap().default_instance().input_pins();
        let names: Vec<&str> = pins.iter().map(|pin| pin.name()).collect();
        assert_eq!(names, vec!["inputImage"]);
        assert_eq!(pins[0].data_type(), DataType::Image);
    }

    #[test]
    fn add_then_find_returns_the_definition() {
        let mut lib = library();
        let id = def_id("2D", "Test", "generator");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        assert_eq!(lib.find(&id).unwrap().id, id);
        assert_eq!(
            lib.definitions().filter(|node| node.id == id).count(),
            1,
            "listed once, alongside the builtins every library is seeded with"
        );
    }

    #[test]
    fn replacing_a_node_replaces_its_prototype() {
        let mut lib = library();
        let id = def_id("2D", "Test", "node");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        assert!(
            lib.find(&id)
                .unwrap()
                .default_instance()
                .input_pins()
                .is_empty()
        );

        lib.add_or_replace_node(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert_eq!(
            lib.find(&id).unwrap().default_instance().input_pins().len(),
            1
        );
        assert_eq!(
            lib.definitions().filter(|node| node.id == id).count(),
            1,
            "replaced, not duplicated"
        );
    }

    /// A shader saved mid-edit must be rejected rather than listed as a node
    /// with no pins, which the editor would draw and the user would wire up.
    #[test]
    fn a_node_that_does_not_parse_is_rejected() {
        let mut lib = library();
        let id = def_id("2D", "Test", "broken");
        assert!(lib.add_or_replace_node(&id, "not an ISF".into()).is_err());
        assert!(lib.find(&id).is_none());
    }

    /// A reload parses off the UI thread and inserts on it: inserting what
    /// the library already has - a save that changed nothing - must not
    /// change the revision, which would recompile the preview.
    #[test]
    fn inserting_a_definition_of_the_same_content_changes_nothing() {
        let mut lib = library();
        let id = def_id("2D", "Test", "node");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        let revision = lib.revision();

        let (same, _) = NodeDefinition::parse(lib.nodes_root(), &id, GENERATOR_ISF).unwrap();
        lib.add_or_replace_definition(same);
        assert_eq!(lib.revision(), revision);

        let (changed, _) = NodeDefinition::parse(lib.nodes_root(), &id, POST_PROCESS_ISF).unwrap();
        lib.add_or_replace_definition(changed);
        assert_ne!(lib.revision(), revision);
        assert_eq!(
            lib.find(&id).unwrap().default_instance().input_pins().len(),
            1
        );
    }

    #[test]
    fn remove_node_clears_from_library() {
        let mut lib = library();
        let id = def_id("2D", "Test", "node");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();
        lib.remove_node(&id);
        assert!(lib.find(&id).is_none());
    }

    /// The library is not only what is on disk: the nodes that have no file
    /// are seeded in, and a hot-reload cannot drop them since no path names
    /// them.
    #[test]
    fn the_switcher_is_in_every_library() {
        let switcher = def_id("Builtin", "Control", "Switcher");
        let lib = library();
        assert!(lib.find(&switcher).is_some());
        assert_eq!(
            lib.find(&switcher).unwrap().default_config,
            NodeConfig::Switcher {
                scenes: vec![],
                transition: None
            }
        );
    }

    /// The roles a switcher's two menus filter by, read off the pins rather
    /// than off which list a node was filed under.
    #[test]
    fn a_generator_is_a_scene_and_a_transition_is_a_transition() {
        let mut lib = library();
        let generator = def_id("2D", "Test", "generator");
        let post = def_id("2D", "Test", "post");
        let crossfade = def_id("2D", "Test", "crossfade");
        lib.add_or_replace_node(&generator, GENERATOR_ISF.into())
            .unwrap();
        lib.add_or_replace_node(&post, POST_PROCESS_ISF.into())
            .unwrap();
        lib.add_or_replace_node(&crossfade, TRANSITION_ISF.into())
            .unwrap();

        assert!(lib.find(&generator).unwrap().is_scene());
        assert!(!lib.find(&post).unwrap().is_scene(), "it takes an image");
        assert!(!lib.find(&generator).unwrap().is_transition());
        assert!(lib.find(&crossfade).unwrap().is_transition());
        assert!(
            !lib.find(&crossfade).unwrap().is_scene(),
            "a transition takes images, so it cannot be a scene"
        );
    }

    #[test]
    fn find_returns_none_for_unknown_id() {
        assert!(library().find(&def_id("2D", "Test", "missing")).is_none());
    }

    #[test]
    fn add_two_nodes_in_same_category_keeps_them_sorted() {
        let mut lib = library();
        lib.add_or_replace_node(&def_id("2D", "Test", "zebra"), GENERATOR_ISF.into())
            .unwrap();
        lib.add_or_replace_node(&def_id("2D", "Test", "alpha"), GENERATOR_ISF.into())
            .unwrap();
        let names: Vec<&str> = lib.tabs()[0].categories[0]
            .nodes
            .iter()
            .map(|node| node.id.name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "zebra"]);
    }

    /// Two instances of one definition must not share a variable-ID scope, and
    /// the label is what separates them.
    #[test]
    fn instantiate_labels_the_instance() {
        let mut lib = library();
        let id = def_id("2D", "Test", "generator");
        lib.add_or_replace_node(&id, GENERATOR_ISF.into()).unwrap();

        let definition = lib.find(&id).unwrap();
        assert_eq!(definition.instantiate("first").label(), Some("first"));
        assert_eq!(definition.instantiate("second").label(), Some("second"));
    }

    #[test]
    fn definition_id_from_path_extracts_three_components() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/tmp/nodes/2D/Test ISF/coco.fs");
        let id = NodeDefinitionId::from_path(&path, &root).unwrap();
        assert_eq!(id.tab, "2D");
        assert_eq!(id.category, "Test ISF");
        assert_eq!(id.name, "coco.fs");
    }

    #[test]
    fn definition_id_errors_if_path_not_under_root() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/elsewhere/foo.fs");
        assert!(NodeDefinitionId::from_path(&path, &root).is_err());
    }

    #[test]
    fn definition_id_errors_if_depth_wrong() {
        let root = PathBuf::from("/tmp/nodes");
        // Only two components (tab/name) - missing category layer.
        let path = PathBuf::from("/tmp/nodes/2D/coco.fs");
        assert!(NodeDefinitionId::from_path(&path, &root).is_err());
    }
}
