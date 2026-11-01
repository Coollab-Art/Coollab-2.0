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

use crate::isf_source::{ImportedFile, IsfSource};
use compiler::data_graph::{DataGraph, DataNode, ErasedDataNode};
use compiler::image::DtnLoadImage;
use compiler::ir::{DtnConstant, DtnSwitcher};
use compiler::isf::{DtnIsf, IsfFiles};
use runtime::operations::prelude::DataType;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{OptionExt, internal_error, user_error};
use values::prelude::PathValue;

/// Hierarchical catalog of the node definitions discovered on disk
/// (Tab -> Category -> Node), in the libraries' folders: the ones we ship,
/// and the user's. Hot-reloaded by the editor as files change. Look up a
/// definition with `find(LibraryEntryId)`.
///
/// The tabs merge the libraries, and never say which an entry comes from: an
/// entry of the user's library shadows a shipped one at the same tab, category
/// and name, which stays findable by its id.
///
/// One flat list of tabs: how nodes should be grouped for the user (generators,
/// modifiers, transitions, ...) is a question about pin semantics that is not
/// settled, and a split baked in here would be a second place that can disagree
/// with the pins. A menu that wants a subset filters on the prototype's pins.
#[derive(Debug, Clone)]
pub struct SceneLibrary {
    tabs: Vec<Tab>,
    /// The shipped entries a user entry hides from `tabs`.
    shadowed: Vec<LibraryEntry>,
    /// Where each library's node files live. Needed to build a prototype, and
    /// held here so that nothing further down the chain has to be told about
    /// it.
    roots: BTreeMap<Library, PathBuf>,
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
    pub nodes: Vec<LibraryEntry>,
}

/// What a node runs: an instance of it with nothing authored on it, and what
/// a freshly placed one starts with. Where it comes from - a library, a
/// project - is its holder's business ([`LibraryEntry`]).
#[derive(Debug, Clone)]
pub struct NodeDefinition {
    /// What the nodes running it are called.
    pub name: String,
    /// What `instantiate` clones, and - see [`default_instance`] - the node a
    /// freshly placed instance is. Private: a caller that reached past
    /// `DataNode` into the concrete type would be back to knowing what an ISF
    /// is.
    ///
    /// [`default_instance`]: NodeDefinition::default_instance
    prototype: Box<dyn ErasedDataNode>,
    /// Also what tells the editor which kind of node this is: a node whose pins
    /// are all there is to it gets `Plain`. Without its keys: the one a plain
    /// node names is the definition itself, which only its holder can name.
    pub default_config: NodeConfig<()>,
    /// What a library read it from: what a project copies. `None` for a
    /// builtin, and for what a project parsed from its own copy.
    source: Option<DefinitionSource>,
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
/// `K` names a definition in the catalog the node is instantiated with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeConfig<K = LibraryEntryId> {
    /// The definition at `K`, with nothing authored on it but its pins.
    Plain(K),
    /// Which scenes a switcher offers, and what it crossfades with. Not *which*
    /// scene is live: that is a blackboard variable, so that a card, the
    /// inspector and OSC all drive the same thing.
    Switcher {
        scenes: Vec<K>,
        transition: Option<K>,
    },
}

/// What a definition was read from.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DefinitionSource {
    Isf(IsfSource),
    Image(ImportedFile),
}

impl DefinitionSource {
    /// Of everything it reads: what tells a version from another.
    pub fn content_hash(&self) -> u64 {
        match self {
            DefinitionSource::Isf(source) => source.content_hash(),
            DefinitionSource::Image(file) => file.content_hash,
        }
    }
}

/// A definition at its place in a library.
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    pub id: LibraryEntryId,
    pub definition: NodeDefinition,
}

impl LibraryEntry {
    /// Parses the node file `content` of the entry at `id`, in the library
    /// whose folder is `root`, with the files beside it it reads - the slow
    /// half of a hot-reload, which needs no library and so runs off the thread
    /// that owns it. A file that no longer parses is rejected here rather than
    /// reaching the editor half-built. Also what loaded differently from what
    /// the file asked for, for the app to show.
    pub fn parse(
        root: &Path,
        id: &LibraryEntryId,
        content: &str,
    ) -> utils::Result<(Self, Vec<utils::Error>)> {
        let folder = root.join(&id.tab).join(&id.category);
        let source = IsfSource::read_beside(&folder, &id.name, content)?;
        let (definition, warnings) = NodeDefinition::isf(&id.name, source)?;
        let entry = Self {
            id: id.clone(),
            definition,
        };
        Ok((entry, warnings))
    }

    /// The image file at `id`, in the library whose folder is `root` - read
    /// once, to hash it.
    // TODO(Web) a browser build gets the library's images elsewhere.
    #[allow(clippy::disallowed_methods)]
    pub fn image(root: &Path, id: &LibraryEntryId) -> utils::Result<Self> {
        let path = root.join(&id.tab).join(&id.category).join(&id.name);
        let content_hash = utils::hash_file(&path)?
            .with_context(|| format!("the image '{}' is not there", path.display()))?;
        let file = ImportedFile { path, content_hash };
        let definition = NodeDefinition::image(&id.name, file.path.clone());
        Ok(Self {
            id: id.clone(),
            definition: NodeDefinition {
                source: Some(DefinitionSource::Image(file)),
                ..definition
            },
        })
    }

    /// What a node placed from it starts with.
    pub fn default_config(&self) -> NodeConfig {
        self.definition
            .default_config
            .map_keys(|()| self.id.clone())
    }
}

impl<K> NodeConfig<K> {
    /// The same config, naming each definition through `key_of`.
    pub fn map_keys<L>(&self, mut key_of: impl FnMut(&K) -> L) -> NodeConfig<L> {
        match self {
            NodeConfig::Plain(key) => NodeConfig::Plain(key_of(key)),
            NodeConfig::Switcher { scenes, transition } => NodeConfig::Switcher {
                scenes: scenes.iter().map(&mut key_of).collect(),
                transition: transition.as_ref().map(key_of),
            },
        }
    }
}

/// Where the definitions a graph names are found: the library, or a project's
/// own copies of it.
pub trait Catalog {
    type Key: Clone + std::fmt::Debug;

    /// The definition at `key`, or an error saying why it is not there and
    /// what to do.
    fn definition(&self, key: &Self::Key) -> utils::Result<&NodeDefinition>;
}

impl Catalog for SceneLibrary {
    type Key = LibraryEntryId;

    fn definition(&self, id: &LibraryEntryId) -> utils::Result<&NodeDefinition> {
        let entry = self.find(id).ok_or_else(|| {
            user_error!(
                "no node named '{}' in category '{}' of tab '{}'",
                id.name,
                id.category,
                id.tab
            )
            .fix("restore its file if it was renamed or deleted on disk")
            .fix("or delete this node")
        })?;
        Ok(&entry.definition)
    }
}

/// The Switcher builtin's identity - what the editor places, and what it looks
/// a placed one's pins up by.
pub fn switcher_definition_id() -> LibraryEntryId {
    LibraryEntryId {
        library: Library::Builtin,
        tab: "Builtin".to_owned(),
        category: "Control".to_owned(),
        name: "Switcher".to_owned(),
    }
}

/// The nodes that are not read off disk. Seeded into every library.
fn builtin_entries() -> Vec<LibraryEntry> {
    let switcher = switcher_definition_id();
    vec![LibraryEntry {
        definition: NodeDefinition {
            name: switcher.name.clone(),
            prototype: Box::new(DtnSwitcher::new()),
            default_config: NodeConfig::Switcher {
                scenes: vec![],
                transition: None,
            },
            source: None,
        },
        id: switcher,
    }]
}

impl NodeDefinition {
    /// The ISF `source`, named `name`. Also what loaded differently from what
    /// the file asked for, for the app to show.
    pub fn isf(
        name: &str,
        source: IsfSource,
    ) -> utils::Result<(NodeDefinition, Vec<utils::Error>)> {
        let (definition, warnings) = Self::isf_text(name, &source.text, source.files())?;
        let definition = NodeDefinition {
            source: Some(DefinitionSource::Isf(source)),
            ..definition
        };
        Ok((definition, warnings))
    }

    /// The ISF `text`, named `name`, reading `files`: what a project parses
    /// its own copy into, with no source to copy.
    pub fn isf_text(
        name: &str,
        text: &str,
        files: IsfFiles,
    ) -> utils::Result<(NodeDefinition, Vec<utils::Error>)> {
        let (prototype, warnings) = DtnIsf::new(text, name, files)?;
        let definition = NodeDefinition {
            name: name.to_owned(),
            prototype: Box::new(prototype),
            default_config: NodeConfig::Plain(()),
            source: None,
        };
        Ok((definition, warnings))
    }

    /// The image file at `path`, relative to where the runtime reads files
    /// from.
    pub fn image(name: &str, path: PathBuf) -> Self {
        let mut graph = DataGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new(path)));
        let mut load = DtnLoadImage::new();
        load.label = Some(name.to_owned());
        load.path.connect(path);
        let image = graph.add_node(load);
        graph.set_output(image);
        NodeDefinition {
            name: name.to_owned(),
            prototype: Box::new(graph),
            default_config: NodeConfig::Plain(()),
            source: None,
        }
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

    /// Of what it was read from, so a reload of the same content changes
    /// nothing: an editor saving a file it did not change. `None` without a
    /// source.
    pub fn content_hash(&self) -> Option<u64> {
        self.source.as_ref().map(DefinitionSource::content_hash)
    }

    pub fn source(&self) -> Option<&DefinitionSource> {
        self.source.as_ref()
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

/// The folders entries are read from.
#[derive(
    Debug,
    Clone,
    Copy,
    Hash,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub enum Library {
    /// The nodes made in code, not read off disk: never copied, no folder.
    Builtin,
    /// The node files we ship.
    Shipped,
    /// The user's own folder.
    User,
}

/// Names an entry of a library: which library, and where in it. Stable for as
/// long as the file is not moved; a project's copy of the entry keeps working
/// when it is, only losing the link to it (`211-Scenes and Library
/// Copies.md`).
#[derive(
    Debug,
    Clone,
    Hash,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub struct LibraryEntryId {
    pub library: Library,
    pub tab: String,
    pub category: String,
    pub name: String,
}

impl LibraryEntryId {
    /// Whether `other` sits at the same tab, category and name, whichever
    /// library: one of the two shadows the other.
    fn same_place(&self, other: &LibraryEntryId) -> bool {
        self.tab == other.tab && self.category == other.category && self.name == other.name
    }

    /// Expects the layout `<root>/<tab>/<category>/<name>`.
    pub fn from_path(
        path: &std::path::Path,
        library: Library,
        root: &std::path::Path,
    ) -> utils::Result<Self> {
        let relative = path.strip_prefix(root).map_err(|_| {
            internal_error!(
                "Node path '{}' is not inside the library folder '{}'",
                path.display(),
                root.display()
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
        Ok(LibraryEntryId {
            library,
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

impl SceneLibrary {
    /// With the shipped nodes in `builtin_root`; the user's library has no
    /// folder until [`Self::with_user_root`].
    pub fn new(builtin_root: impl Into<PathBuf>) -> Self {
        let mut library = Self {
            tabs: vec![],
            shadowed: vec![],
            roots: BTreeMap::from([(Library::Shipped, builtin_root.into())]),
            revision: 0,
        };
        // Seeded once: a builtin has no file under the roots, so nothing a
        // hot-reload does can drop it.
        for entry in builtin_entries() {
            get_or_create_tab_mut(&mut library.tabs, &entry.id.tab)
                .get_or_create_category_mut(&entry.id.category)
                .add_or_replace_entry(entry);
        }
        library
    }

    pub fn with_user_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.roots.insert(Library::User, root.into());
        self
    }

    /// Each library's folder.
    pub fn roots(&self) -> &BTreeMap<Library, PathBuf> {
        &self.roots
    }

    pub fn root(&self, library: Library) -> Option<&Path> {
        self.roots.get(&library).map(PathBuf::as_path)
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// Parse `content` as ISF and insert/update the node at `id`: what
    /// [`LibraryEntry::parse`] then [`Self::add_or_replace_entry`] do,
    /// for a caller with nothing to keep off the thread that owns the library.
    /// Returns the definition's warnings.
    pub fn add_or_replace_node(
        &mut self,
        id: &LibraryEntryId,
        content: String,
    ) -> utils::Result<Vec<utils::Error>> {
        let root = self
            .root(id.library)
            .with_internal_context(|| format!("no folder for the {:?} library", id.library))?;
        let (entry, warnings) = LibraryEntry::parse(root, id, &content)?;
        self.add_or_replace_entry(entry);
        Ok(warnings)
    }

    /// Inserts or replaces the node at `entry.id`. An entry of the content
    /// the library already has changes nothing, not even the revision.
    pub fn add_or_replace_entry(&mut self, entry: LibraryEntry) {
        let content_hash = entry.definition.content_hash();
        if content_hash.is_some()
            && self
                .find(&entry.id)
                .is_some_and(|known| known.definition.content_hash() == content_hash)
        {
            return;
        }
        self.revision += 1;
        if let Some(shadowed) = self
            .shadowed
            .iter_mut()
            .find(|shadowed| shadowed.id == entry.id)
        {
            *shadowed = entry;
            return;
        }
        let shown = self.shown_at(&entry.id).map(|shown| shown.id.clone());
        match shown {
            // A user entry hides a shipped one; a shipped one stays hidden
            // behind the user's.
            Some(shown) if shown.library == Library::User && entry.id.library != Library::User => {
                self.shadowed.push(entry);
                return;
            }
            Some(shown) if shown != entry.id => {
                if let Some(hidden) = self.take_shown(&shown) {
                    self.shadowed.push(hidden);
                }
            }
            _ => {}
        }
        get_or_create_tab_mut(&mut self.tabs, &entry.id.tab)
            .get_or_create_category_mut(&entry.id.category)
            .add_or_replace_entry(entry);
    }

    /// A shipped entry the removed one hid shows again.
    pub fn remove_node(&mut self, id: &LibraryEntryId) {
        self.revision += 1;
        if let Some(position) = self.shadowed.iter().position(|shadowed| shadowed.id == *id) {
            self.shadowed.remove(position);
            return;
        }
        if self.take_shown(id).is_none() {
            return;
        }
        if let Some(position) = self
            .shadowed
            .iter()
            .position(|shadowed| shadowed.id.same_place(id))
        {
            let hidden = self.shadowed.remove(position);
            get_or_create_tab_mut(&mut self.tabs, &hidden.id.tab)
                .get_or_create_category_mut(&hidden.id.category)
                .add_or_replace_entry(hidden);
        }
    }

    /// The entry the tabs show at `id`'s tab, category and name, whichever
    /// library it is from.
    fn shown_at(&self, id: &LibraryEntryId) -> Option<&LibraryEntry> {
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

    fn take_shown(&mut self, id: &LibraryEntryId) -> Option<LibraryEntry> {
        let category = self
            .tabs
            .iter_mut()
            .find(|tab| tab.name == id.tab)?
            .categories
            .iter_mut()
            .find(|category| category.name == id.category)?;
        let position = category.nodes.iter().position(|node| node.id == *id)?;
        Some(category.nodes.remove(position))
    }

    /// Changes whenever a node is added, replaced or removed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Resolve a `LibraryEntryId` to its entry, shown or shadowed.
    /// Returns `None` if no node matches (e.g. the library was hot-reloaded and
    /// the node was removed/renamed).
    pub fn find(&self, id: &LibraryEntryId) -> Option<&LibraryEntry> {
        self.shown_at(id)
            .filter(|shown| shown.id == *id)
            .or_else(|| self.shadowed.iter().find(|shadowed| shadowed.id == *id))
    }

    /// Every entry, flattened. For a consumer that wants all of them
    /// whatever tab they sit in - the compile-everything test, a search box.
    pub fn entries(&self) -> impl Iterator<Item = &LibraryEntry> {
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
    fn add_or_replace_entry(&mut self, entry: LibraryEntry) {
        match self
            .nodes
            .binary_search_by(|node| node.id.name.cmp(&entry.id.name))
        {
            Ok(position) => self.nodes[position] = entry,
            Err(position) => self.nodes.insert(position, entry),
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

    fn def_id(tab: &str, category: &str, name: &str) -> LibraryEntryId {
        LibraryEntryId {
            library: Library::Shipped,
            tab: tab.into(),
            category: category.into(),
            name: name.into(),
        }
    }

    fn library() -> SceneLibrary {
        SceneLibrary::new("nodes")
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

        let pins = lib
            .find(&id)
            .unwrap()
            .definition
            .default_instance()
            .input_pins();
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
            lib.entries().filter(|node| node.id == id).count(),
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
                .definition
                .default_instance()
                .input_pins()
                .is_empty()
        );

        lib.add_or_replace_node(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert_eq!(
            lib.find(&id)
                .unwrap()
                .definition
                .default_instance()
                .input_pins()
                .len(),
            1
        );
        assert_eq!(
            lib.entries().filter(|node| node.id == id).count(),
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

        let (same, _) =
            LibraryEntry::parse(lib.root(Library::Shipped).unwrap(), &id, GENERATOR_ISF).unwrap();
        lib.add_or_replace_entry(same);
        assert_eq!(lib.revision(), revision);

        let (changed, _) =
            LibraryEntry::parse(lib.root(Library::Shipped).unwrap(), &id, POST_PROCESS_ISF)
                .unwrap();
        lib.add_or_replace_entry(changed);
        assert_ne!(lib.revision(), revision);
        assert_eq!(
            lib.find(&id)
                .unwrap()
                .definition
                .default_instance()
                .input_pins()
                .len(),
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
        let switcher = switcher_definition_id();
        let lib = library();
        assert!(lib.find(&switcher).is_some());
        assert_eq!(
            lib.find(&switcher).unwrap().default_config(),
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

        assert!(lib.find(&generator).unwrap().definition.is_scene());
        assert!(
            !lib.find(&post).unwrap().definition.is_scene(),
            "it takes an image"
        );
        assert!(!lib.find(&generator).unwrap().definition.is_transition());
        assert!(lib.find(&crossfade).unwrap().definition.is_transition());
        assert!(
            !lib.find(&crossfade).unwrap().definition.is_scene(),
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

        let definition = &lib.find(&id).unwrap().definition;
        assert_eq!(definition.instantiate("first").label(), Some("first"));
        assert_eq!(definition.instantiate("second").label(), Some("second"));
    }

    fn shown(lib: &SceneLibrary) -> Vec<LibraryEntryId> {
        lib.entries()
            .map(|definition| definition.id.clone())
            .collect()
    }

    /// The user's entry hides the shipped one at the same place, which stays
    /// findable - a project's copy still names it - and shows again once the
    /// user's goes, whatever order the two arrive in.
    #[test]
    fn a_user_entry_shadows_a_shipped_one_at_the_same_place() {
        let shipped = def_id("2D", "Test", "node");
        let user = LibraryEntryId {
            library: Library::User,
            ..shipped.clone()
        };
        for user_first in [false, true] {
            let mut lib = library().with_user_root("user");
            let order = if user_first {
                [&user, &shipped]
            } else {
                [&shipped, &user]
            };
            for id in order {
                lib.add_or_replace_node(id, GENERATOR_ISF.into()).unwrap();
            }
            assert!(shown(&lib).contains(&user));
            assert!(!shown(&lib).contains(&shipped));
            assert!(lib.find(&shipped).is_some());

            lib.remove_node(&user);
            assert!(shown(&lib).contains(&shipped));
            assert!(lib.find(&user).is_none());
        }
    }

    #[test]
    fn definition_id_from_path_extracts_three_components() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/tmp/nodes/2D/Test ISF/coco.fs");
        let id = LibraryEntryId::from_path(&path, Library::Shipped, &root).unwrap();
        assert_eq!(id.tab, "2D");
        assert_eq!(id.category, "Test ISF");
        assert_eq!(id.name, "coco.fs");
    }

    #[test]
    fn definition_id_errors_if_path_not_under_root() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/elsewhere/foo.fs");
        assert!(LibraryEntryId::from_path(&path, Library::Shipped, &root).is_err());
    }

    #[test]
    fn definition_id_errors_if_depth_wrong() {
        let root = PathBuf::from("/tmp/nodes");
        // Only two components (tab/name) - missing category layer.
        let path = PathBuf::from("/tmp/nodes/2D/coco.fs");
        assert!(LibraryEntryId::from_path(&path, Library::Shipped, &root).is_err());
    }

    /// An edited vertex shader is a new version of its node, so a project's
    /// copy of it offers the update.
    #[test]
    fn the_content_hash_covers_the_vertex_shader() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("2D").join("Test");
        std::fs::create_dir_all(&folder).unwrap();
        let id = def_id("2D", "Test", "a.fs");
        let hash = || {
            let (entry, _) = LibraryEntry::parse(root.path(), &id, GENERATOR_ISF).unwrap();
            entry.definition.content_hash().unwrap()
        };
        let without = hash();
        assert_eq!(without, utils::stable_hash(GENERATOR_ISF));
        std::fs::write(folder.join("a.vs"), "void main() {}").unwrap();
        let with = hash();
        std::fs::write(folder.join("a.vs"), "void main() { }").unwrap();
        assert_ne!(with, without);
        assert_ne!(hash(), with);
    }
}
