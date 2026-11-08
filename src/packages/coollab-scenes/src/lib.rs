//! The library of scenes the user can place: those we ship and their own.
//! A scene in the library holds its source, with the files it reads found on
//! disk and hashed - what a project copies of it, so the project never
//! depends on where the library is (`211-Scenes and Library Copies.md`) - and
//! the scene ready to be placed, its pins read by the scene's format. Reading
//! them is cheap: an ISF's header is parsed, no GLSL, no naga; the scene
//! compiles the first time a graph placing it is built. See
//! `214-Scene Formats.md` and `224-Scenes as Called Functions.md`.
//!
//! [`FileSource`] is the closed set of formats Coollab reads files of.

mod source;

pub use source::FileSource;

use isf::IsfSource;
use scene_format::{CallableScene, FileOnDisk, SceneFormat};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{OptionExt, internal_error, user_error};

/// Hierarchical catalog of the entries discovered on disk (Tab -> Category ->
/// Entry), in the libraries' folders: the ones we ship, and the user's.
/// Hot-reloaded by the editor as files change. Look up an entry with
/// `find(SceneInLibraryId)`.
///
/// The tabs merge the libraries, and never say which an entry comes from: an
/// entry of the user's library shadows a shipped one at the same tab, category
/// and name, which stays findable by its id.
///
/// One flat list of tabs: how scenes should be grouped for the user
/// (generators, modifiers, transitions, ...) is a question about pin semantics
/// that is not settled, and a split baked in here would be a second place that
/// can disagree with the pins. A menu that wants a subset filters on the
/// scene's pins.
#[derive(Debug, Clone)]
pub struct SceneLibrary {
    tabs: Vec<Tab>,
    /// The shipped entries a user entry hides from `tabs`.
    shadowed: Vec<SceneInLibrary>,
    /// Where each library's files live. Needed to read an entry, and held
    /// here so that nothing further down the chain has to be told about it.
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
    pub entries: Vec<SceneInLibrary>,
}

/// A scene at its place in a library: what a project copies of it, and the
/// scene ready to be placed, whose pins the menus show.
#[derive(Debug, Clone)]
pub struct SceneInLibrary {
    pub id: SceneInLibraryId,
    /// Its signature always loads: an entry whose does not is rejected.
    pub scene: CallableScene,
    /// What the library read it from: what a project copies.
    source: FileSource<FileOnDisk>,
}

impl SceneInLibrary {
    /// The entry at `id`, read from the file at its place in the library whose
    /// folder is `root`, with the files beside it it reads - the slow half of
    /// a hot-reload, which needs no library and so runs off the thread that
    /// owns it. A file that no longer parses is rejected here rather than
    /// reaching the editor half-built. Also what loaded differently from what
    /// the file asked for, for the app to show.
    pub fn read(root: &Path, id: &SceneInLibraryId) -> utils::Result<(Self, Vec<utils::Error>)> {
        let path = root.join(&id.tab).join(&id.category).join(&id.name);
        Self::from_source(id, FileSource::read(&path)?)
    }

    /// The ISF entry at `id` holding `fragment`, in the library whose folder is
    /// `root`, with the files beside its place it reads: [`Self::read`] for a
    /// caller holding the text - a test, mostly.
    pub fn parse(
        root: &Path,
        id: &SceneInLibraryId,
        fragment: &str,
    ) -> utils::Result<(Self, Vec<utils::Error>)> {
        let folder = root.join(&id.tab).join(&id.category);
        let source = IsfSource::read_beside(&folder, &id.name, fragment)?;
        Self::from_source(id, FileSource::Isf(source))
    }

    /// The entry at `id` holding `source`; an error if its signature does
    /// not load. Its compile waits for a graph placing it.
    pub fn from_source(
        id: &SceneInLibraryId,
        source: FileSource<FileOnDisk>,
    ) -> utils::Result<(Self, Vec<utils::Error>)> {
        let (scene, warnings) =
            CallableScene::of(id.name.clone(), source.content_hash(), source.clone());
        scene.signature()?;
        let entry = Self {
            id: id.clone(),
            scene,
            source,
        };
        Ok((entry, warnings))
    }

    /// What a project copies of it.
    pub fn source(&self) -> &FileSource<FileOnDisk> {
        &self.source
    }

    /// Of what it was read from, so a reload of the same content changes
    /// nothing: an editor saving a file it did not change.
    pub fn content_hash(&self) -> u64 {
        self.source.content_hash()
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
    /// The library we ship.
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
pub struct SceneInLibraryId {
    pub library: Library,
    pub tab: String,
    pub category: String,
    pub name: String,
}

impl SceneInLibraryId {
    /// Whether `other` sits at the same tab, category and name, whichever
    /// library: one of the two shadows the other.
    fn same_place(&self, other: &SceneInLibraryId) -> bool {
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
                "the library file '{}' is not in a '<tab>/<category>/' folder of the library folder",
                relative.display()
            )
            .fix("move it into a category folder, inside a tab folder of the library folder"));
        }
        Ok(SceneInLibraryId {
            library,
            tab: components[0].into(),
            category: components[1].into(),
            name: components[2].into(), // TODO(Compiler) do we need to remove the extension?
        })
    }
}

impl SceneLibrary {
    /// With the shipped scenes in `shipped_root`; the user's library has no
    /// folder until [`Self::with_user_root`].
    pub fn new(shipped_root: impl Into<PathBuf>) -> Self {
        Self {
            tabs: vec![],
            shadowed: vec![],
            roots: BTreeMap::from([(Library::Shipped, shipped_root.into())]),
            revision: 0,
        }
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

    /// Parses `fragment` as an ISF and inserts or updates the entry at `id`:
    /// what [`SceneInLibrary::parse`] then [`Self::add_or_replace_entry`] do,
    /// for a caller with nothing to keep off the thread that owns the library.
    /// Returns what loaded differently than the file asked for.
    pub fn add_or_replace_isf(
        &mut self,
        id: &SceneInLibraryId,
        fragment: String,
    ) -> utils::Result<Vec<utils::Error>> {
        let root = self
            .root(id.library)
            .with_internal_context(|| format!("no folder for the {:?} library", id.library))?;
        let (entry, warnings) = SceneInLibrary::parse(root, id, &fragment)?;
        self.add_or_replace_entry(entry);
        Ok(warnings)
    }

    /// Inserts or replaces the entry at `entry.id`. An entry of the content
    /// the library already has changes nothing, not even the revision.
    pub fn add_or_replace_entry(&mut self, entry: SceneInLibrary) {
        let content_hash = entry.content_hash();
        if self
            .find(&entry.id)
            .is_some_and(|known| known.content_hash() == content_hash)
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
    pub fn remove_entry(&mut self, id: &SceneInLibraryId) {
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
    fn shown_at(&self, id: &SceneInLibraryId) -> Option<&SceneInLibrary> {
        self.tabs
            .iter()
            .find(|tab| tab.name == id.tab)?
            .categories
            .iter()
            .find(|category| category.name == id.category)?
            .entries
            .iter()
            .find(|entry| entry.id.name == id.name)
    }

    fn take_shown(&mut self, id: &SceneInLibraryId) -> Option<SceneInLibrary> {
        let category = self
            .tabs
            .iter_mut()
            .find(|tab| tab.name == id.tab)?
            .categories
            .iter_mut()
            .find(|category| category.name == id.category)?;
        let position = category
            .entries
            .iter()
            .position(|entry| entry.id == *id)?;
        Some(category.entries.remove(position))
    }

    /// Changes whenever a node is added, replaced or removed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Resolve a `SceneInLibraryId` to its entry, shown or shadowed.
    /// Returns `None` if no node matches (e.g. the library was hot-reloaded and
    /// the node was removed/renamed).
    pub fn find(&self, id: &SceneInLibraryId) -> Option<&SceneInLibrary> {
        self.shown_at(id)
            .filter(|shown| shown.id == *id)
            .or_else(|| self.shadowed.iter().find(|shadowed| shadowed.id == *id))
    }

    /// Every entry, flattened. For a consumer that wants all of them
    /// whatever tab they sit in - the compile-everything test, a search box.
    pub fn entries(&self) -> impl Iterator<Item = &SceneInLibrary> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.categories.iter())
            .flat_map(|category| category.entries.iter())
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
            entries: vec![],
        }
    }

    // TODO(Compiler) add a "priority" to nodes and sort according to that?
    fn add_or_replace_entry(&mut self, entry: SceneInLibrary) {
        match self
            .entries
            .binary_search_by(|known| known.id.name.cmp(&entry.id.name))
        {
            Ok(position) => self.entries[position] = entry,
            Err(position) => self.entries.insert(position, entry),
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

    fn entry_id(tab: &str, category: &str, name: &str) -> SceneInLibraryId {
        SceneInLibraryId {
            library: Library::Shipped,
            tab: tab.into(),
            category: category.into(),
            name: name.into(),
        }
    }

    fn library() -> SceneLibrary {
        SceneLibrary::new("nodes")
    }

    /// The pins of an entry's scene, from its signature.
    fn input_pins(lib: &SceneLibrary, id: &SceneInLibraryId) -> Vec<(String, DataType)> {
        lib.find(id)
            .unwrap()
            .scene
            .signature()
            .unwrap()
            .inputs
            .iter()
            .map(|pin| (pin.name.clone(), pin.data_type()))
            .collect()
    }

    /// An entry's pins *are* the pins its format declares, so an input the
    /// format gives no pin to is simply absent - there is no second list
    /// filtering it out.
    #[test]
    fn an_entrys_pins_are_its_signatures() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "post");
        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();

        let pins = input_pins(&lib, &id);
        let names: Vec<&str> = pins.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["inputImage"]);
        assert_eq!(pins[0].1, DataType::Image);
    }

    #[test]
    fn add_then_find_returns_the_entry() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "generator");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        assert_eq!(lib.find(&id).unwrap().id, id);
        assert_eq!(lib.entries().filter(|entry| entry.id == id).count(), 1);
    }

    #[test]
    fn replacing_an_entry_replaces_its_scene() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "node");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        assert!(input_pins(&lib, &id).is_empty());

        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert_eq!(input_pins(&lib, &id).len(), 1);
        assert_eq!(
            lib.entries().filter(|entry| entry.id == id).count(),
            1,
            "replaced, not duplicated"
        );
    }

    /// A shader saved mid-edit must be rejected rather than listed as a node
    /// with no pins, which the editor would draw and the user would wire up.
    #[test]
    fn a_node_that_does_not_parse_is_rejected() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "broken");
        assert!(lib.add_or_replace_isf(&id, "not an ISF".into()).is_err());
        assert!(lib.find(&id).is_none());
    }

    /// A reload parses off the UI thread and inserts on it: inserting what
    /// the library already has - a save that changed nothing - must not
    /// change the revision, which would recompile the preview.
    #[test]
    fn inserting_an_entry_of_the_same_content_changes_nothing() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "node");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        let revision = lib.revision();

        let (same, _) =
            SceneInLibrary::parse(lib.root(Library::Shipped).unwrap(), &id, GENERATOR_ISF).unwrap();
        lib.add_or_replace_entry(same);
        assert_eq!(lib.revision(), revision);

        let (changed, _) =
            SceneInLibrary::parse(lib.root(Library::Shipped).unwrap(), &id, POST_PROCESS_ISF)
                .unwrap();
        lib.add_or_replace_entry(changed);
        assert_ne!(lib.revision(), revision);
        assert_eq!(input_pins(&lib, &id).len(), 1);
    }

    #[test]
    fn remove_entry_clears_from_library() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "node");
        lib.add_or_replace_isf(&id, GENERATOR_ISF.into()).unwrap();
        lib.remove_entry(&id);
        assert!(lib.find(&id).is_none());
    }

    #[test]
    fn find_returns_none_for_unknown_id() {
        assert!(library().find(&entry_id("2D", "Test", "missing")).is_none());
    }

    #[test]
    fn add_two_nodes_in_same_category_keeps_them_sorted() {
        let mut lib = library();
        lib.add_or_replace_isf(&entry_id("2D", "Test", "zebra"), GENERATOR_ISF.into())
            .unwrap();
        lib.add_or_replace_isf(&entry_id("2D", "Test", "alpha"), GENERATOR_ISF.into())
            .unwrap();
        let names: Vec<&str> = lib.tabs()[0].categories[0]
            .entries
            .iter()
            .map(|entry| entry.id.name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "zebra"]);
    }

    fn shown(lib: &SceneLibrary) -> Vec<SceneInLibraryId> {
        lib.entries()
            .map(|entry| entry.id.clone())
            .collect()
    }

    /// The user's entry hides the shipped one at the same place, which stays
    /// findable - a project's copy still names it - and shows again once the
    /// user's goes, whatever order the two arrive in.
    #[test]
    fn a_user_entry_shadows_a_shipped_one_at_the_same_place() {
        let shipped = entry_id("2D", "Test", "node");
        let user = SceneInLibraryId {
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
                lib.add_or_replace_isf(id, GENERATOR_ISF.into()).unwrap();
            }
            assert!(shown(&lib).contains(&user));
            assert!(!shown(&lib).contains(&shipped));
            assert!(lib.find(&shipped).is_some());

            lib.remove_entry(&user);
            assert!(shown(&lib).contains(&shipped));
            assert!(lib.find(&user).is_none());
        }
    }

    #[test]
    fn entry_id_from_path_extracts_three_components() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/tmp/nodes/2D/Test ISF/coco.fs");
        let id = SceneInLibraryId::from_path(&path, Library::Shipped, &root).unwrap();
        assert_eq!(id.tab, "2D");
        assert_eq!(id.category, "Test ISF");
        assert_eq!(id.name, "coco.fs");
    }

    #[test]
    fn entry_id_errors_if_path_not_under_root() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/elsewhere/foo.fs");
        assert!(SceneInLibraryId::from_path(&path, Library::Shipped, &root).is_err());
    }

    #[test]
    fn entry_id_errors_if_depth_wrong() {
        let root = PathBuf::from("/tmp/nodes");
        // Only two components (tab/name) - missing category layer.
        let path = PathBuf::from("/tmp/nodes/2D/coco.fs");
        assert!(SceneInLibraryId::from_path(&path, Library::Shipped, &root).is_err());
    }

    /// An edited vertex shader is a new version of its node, so a project's
    /// copy of it offers the update.
    #[test]
    fn the_content_hash_covers_the_vertex_shader() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("2D").join("Test");
        std::fs::create_dir_all(&folder).unwrap();
        let id = entry_id("2D", "Test", "a.fs");
        let hash = || {
            let (entry, _) = SceneInLibrary::parse(root.path(), &id, GENERATOR_ISF).unwrap();
            entry.content_hash()
        };
        let without = hash();
        std::fs::write(folder.join("a.vs"), "void main() {}").unwrap();
        let with = hash();
        std::fs::write(folder.join("a.vs"), "void main() { }").unwrap();
        assert_ne!(with, without);
        assert_ne!(hash(), with);
    }
}
