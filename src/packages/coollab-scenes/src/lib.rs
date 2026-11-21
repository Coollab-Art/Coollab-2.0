//! The library of entries the user can place - scenes, and the particle
//! rules, which no scene is: those built in, those we ship and the user's
//! own. An entry holds its source, with the files it reads found on disk and
//! hashed - what a project copies of it, so the project never depends on
//! where the library is (`211-Scenes and Library Copies.md`) - and its
//! interface, the pins the menus show. Reading it is cheap for a scene: an
//! ISF's header is parsed, no GLSL, no naga; a scene compiles once a project
//! holds its copy and a graph placing it is built. A rule is reflected, its
//! WGSL validated. See `214-Scene Formats.md` and
//! `224-Scenes as Called Functions.md`.
//!
//! [`CopySource`] is the closed set of formats Coollab reads files of - a
//! scene's ([`SceneCopySource`]), or a particle rule's - and the built-in
//! one, scenes defined in Rust, which the library lists in the tabs their
//! definitions name. Each format declares the extensions of its files and
//! the files they read ([`Format::extensions`], [`Format::reads`]), which the
//! editor watches.

mod source;

pub use source::{CopySource, Format, SceneCopySource};

use compiler::particles::ReflectedRule;
use coollab_formats::{BuiltInScene, ParticleRuleText, built_in_scenes};
use isf::IsfSource;
use scene_format::{FileFormat, FileOnDisk};
use slots::Interface;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, get_or_insert_sorted, user_error};

/// Hierarchical catalog of the entries discovered on disk (Tab -> Category ->
/// Entry), in the libraries' folders: the ones we ship, and the user's.
/// Hot-reloaded by the editor as files change. Look up an entry with
/// `find(LibraryEntryId)`.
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
    shadowed: Vec<LibraryEntry>,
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
    pub entries: Vec<LibraryEntry>,
}

/// A scene or a particle rule at its place in a library: what a project
/// copies of it, and its pins, which the menus show. Its name is `id.name`.
#[derive(Debug, Clone)]
pub struct LibraryEntry {
    pub id: LibraryEntryId,
    /// Always loads: an entry whose interface does not is rejected.
    interface: Arc<Interface>,
    /// What the library read it from: what a project copies.
    source: CopySource<FileOnDisk>,
    /// A particle rule's reflection, made once as it is read, beside its
    /// interface: what the nodes menu tells of placing it.
    rule: Option<Arc<ReflectedRule>>,
    /// `source`'s, hashed once as it is read, off the thread that owns the
    /// library.
    version_hash: u64,
}

impl LibraryEntry {
    /// The entry at `id`, read with the files beside it it reads; an error if
    /// its interface does not load. Also what loaded differently than the file
    /// asked for.
    pub fn read(root: &Path, id: &LibraryEntryId) -> Result<(Self, Vec<Error>)> {
        let path = root.join(&id.tab).join(&id.category).join(&id.name);
        Self::from_source(id, CopySource::read(&path)?)
    }

    /// [`Self::read`] for a caller holding the fragment's text.
    pub fn read_isf_beside(
        root: &Path,
        id: &LibraryEntryId,
        fragment: &str,
    ) -> Result<(Self, Vec<Error>)> {
        let folder = root.join(&id.tab).join(&id.category);
        let source = IsfSource::read_beside(&folder, &id.name, fragment)?;
        Self::from_source(id, CopySource::Scene(SceneCopySource::Isf(source)))
    }

    /// The particle rule `text` at `id`, as reading its file gives it, for a
    /// caller holding the text; an error if it does not load.
    pub fn of_particle_rule(id: &LibraryEntryId, text: &str) -> Result<(Self, Vec<Error>)> {
        let source = CopySource::ParticleRule(ParticleRuleText {
            text: text.to_owned(),
        });
        Self::from_source(id, source)
    }

    /// The entry listing the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Result<Self> {
        let id = LibraryEntryId::built_in(scene);
        let (entry, _) = Self::from_source(
            &id,
            CopySource::Scene(SceneCopySource::BuiltIn(scene.source())),
        )
        .with_internal_context(|| format!("listing the built-in scene '{}'", scene.id))?;
        Ok(entry)
    }

    /// The entry at `id` holding `source`; an error if its interface does
    /// not load.
    fn from_source(
        id: &LibraryEntryId,
        source: CopySource<FileOnDisk>,
    ) -> Result<(Self, Vec<Error>)> {
        let (interface, warnings, rule) = match &source {
            CopySource::ParticleRule(text) => {
                let (rule, interface) = text.reflect_with_interface()?;
                (interface, Vec::new(), Some(Arc::new(rule)))
            }
            CopySource::Scene(_) => {
                let (interface, warnings) = source.interface()?;
                (interface, warnings, None)
            }
        };
        let entry = Self {
            id: id.clone(),
            interface: Arc::new(interface),
            version_hash: source.version_hash(),
            source,
            rule,
        };
        Ok((entry, warnings))
    }

    /// The rule it holds, reflected; `None` for a scene.
    pub fn rule(&self) -> Option<&Arc<ReflectedRule>> {
        self.rule.as_ref()
    }

    pub fn interface(&self) -> &Arc<Interface> {
        &self.interface
    }

    /// What a project copies of it.
    pub fn source(&self) -> &CopySource<FileOnDisk> {
        &self.source
    }

    /// Its source's [`CopySource::version_hash`].
    pub fn version_hash(&self) -> u64 {
        self.version_hash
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
    /// The scenes defined in Rust (`coollab_formats::built_in_scenes`), in no
    /// folder.
    BuiltIn,
}

/// Names an entry of a library: which library, and where in it. Stable for as
/// long as the file is not moved; a project's copy of the entry keeps working
/// when it is, only losing the link to it
/// (`211-Scenes and Library Copies.md`).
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
    /// Where the library lists the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Self {
        Self {
            library: Library::BuiltIn,
            tab: scene.tab.to_owned(),
            category: scene.category.to_owned(),
            name: scene.label.to_owned(),
        }
    }

    /// What a menu lists it as: its file's name without the extension, a
    /// built-in scene's label as it is.
    pub fn display_name(&self) -> &str {
        match self.library {
            Library::BuiltIn => &self.name,
            Library::Shipped | Library::User => Path::new(&self.name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&self.name),
        }
    }

    /// Whether `other` sits at the same tab, category and name, whichever
    /// library: one of the two shadows the other.
    fn same_place(&self, other: &LibraryEntryId) -> bool {
        self.tab == other.tab && self.category == other.category && self.name == other.name
    }

    /// Expects the layout `<root>/<tab>/<category>/<name>`.
    pub fn from_path(path: &Path, library: Library, root: &Path) -> Result<Self> {
        let relative = path.strip_prefix(root).with_internal_context(|| {
            format!(
                "the scene file '{}' is not inside the library folder '{}'",
                path.display(),
                root.display()
            )
        })?;
        let components = relative
            .components()
            .map(|component| {
                component
                    .as_os_str()
                    .to_str()
                    .with_context(|| {
                        format!("the library path '{}' is not valid UTF-8", path.display())
                    })
                    .fix("rename it with plain characters")
            })
            .collect::<Result<Vec<&str>>>()?;
        if components.len() != 3 {
            return Err(user_error!(
                "the library file '{}' is not in a '<tab>/<category>/' folder of the library folder",
                relative.display()
            )
            .fix("move it into a category folder, inside a tab folder of the library folder"));
        }
        Ok(LibraryEntryId {
            library,
            tab: components[0].into(),
            category: components[1].into(),
            name: components[2].into(), // TODO(Compiler) do we need to remove the extension?
        })
    }
}

impl SceneLibrary {
    /// With the built-in scenes, the shipped ones to be read from
    /// `shipped_root`; the user's library has no folder until
    /// [`Self::with_user_root`].
    pub fn new(shipped_root: impl Into<PathBuf>) -> Result<Self> {
        let mut library = Self {
            tabs: vec![],
            shadowed: vec![],
            roots: BTreeMap::from([(Library::Shipped, shipped_root.into())]),
            revision: 0,
        };
        for scene in built_in_scenes() {
            library.add_or_replace_entry(LibraryEntry::built_in(scene)?);
        }
        Ok(library)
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
    /// what [`LibraryEntry::read_isf_beside`] then [`Self::add_or_replace_entry`] do,
    /// for a caller with nothing to keep off the thread that owns the library.
    /// Returns what loaded differently than the file asked for.
    pub fn add_or_replace_isf(
        &mut self,
        id: &LibraryEntryId,
        fragment: String,
    ) -> Result<Vec<Error>> {
        let root = self
            .root(id.library)
            .with_internal_context(|| format!("no folder for the {:?} library", id.library))?;
        let (entry, warnings) = LibraryEntry::read_isf_beside(root, id, &fragment)?;
        self.add_or_replace_entry(entry);
        Ok(warnings)
    }

    /// Inserts or replaces the entry at `entry.id`. An entry of the version
    /// the library already has - an editor saving a file it did not change -
    /// changes nothing, not even the revision.
    pub fn add_or_replace_entry(&mut self, entry: LibraryEntry) {
        if self
            .find(&entry.id)
            .is_some_and(|known| known.version_hash == entry.version_hash)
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
        self.show(entry);
    }

    /// A shipped entry the removed one hid shows again. Removing an entry the
    /// library lacks changes nothing, not even the revision.
    pub fn remove_entry(&mut self, id: &LibraryEntryId) {
        if let Some(position) = self.shadowed.iter().position(|shadowed| shadowed.id == *id) {
            self.shadowed.remove(position);
            self.revision += 1;
            return;
        }
        if self.take_shown(id).is_none() {
            return;
        }
        self.revision += 1;
        if let Some(position) = self
            .shadowed
            .iter()
            .position(|shadowed| shadowed.id.same_place(id))
        {
            let hidden = self.shadowed.remove(position);
            self.show(hidden);
        }
    }

    /// Puts `entry` in the tabs, at its tab and category, made if missing.
    fn show(&mut self, entry: LibraryEntry) {
        self.get_or_create_tab_mut(&entry.id.tab)
            .get_or_create_category_mut(&entry.id.category)
            .add_or_replace_entry(entry);
    }

    /// Kept in name order: inserted at its position.
    // TODO(Compiler) add a "priority" to tabs and sort according to that
    fn get_or_create_tab_mut(&mut self, tab_name: &str) -> &mut Tab {
        get_or_insert_sorted(
            &mut self.tabs,
            tab_name,
            |tab| tab.name.as_str(),
            || Tab::new(tab_name.into()),
        )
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
            .entries
            .iter()
            .find(|entry| entry.id.name == id.name)
    }

    /// The shown entry, if it is exactly `id` (library included). A category,
    /// then a tab, it leaves empty goes, as a fresh load would never make it.
    fn take_shown(&mut self, id: &LibraryEntryId) -> Option<LibraryEntry> {
        let tab_position = self.tabs.iter().position(|tab| tab.name == id.tab)?;
        let tab = self.tabs.get_mut(tab_position)?;
        let category_position = tab
            .categories
            .iter()
            .position(|category| category.name == id.category)?;
        let category = tab.categories.get_mut(category_position)?;
        let position = category.entries.iter().position(|entry| entry.id == *id)?;
        let taken = category.entries.remove(position);
        if category.entries.is_empty() {
            tab.categories.remove(category_position);
            if tab.categories.is_empty() {
                self.tabs.remove(tab_position);
            }
        }
        Some(taken)
    }

    /// Changes whenever an entry is added, replaced or removed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Shown or shadowed; `None` when no entry has that id (e.g. removed or
    /// renamed by a hot-reload).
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
            .flat_map(|category| category.entries.iter())
    }
}

impl Tab {
    fn new(name: String) -> Self {
        Self {
            name,
            categories: vec![],
        }
    }

    /// Kept in name order: inserted at its position.
    // TODO(Compiler) add a "priority" to categories and sort according to that
    fn get_or_create_category_mut(&mut self, category_name: &str) -> &mut Category {
        get_or_insert_sorted(
            &mut self.categories,
            category_name,
            |category| category.name.as_str(),
            || Category::new(category_name.into()),
        )
    }
}

impl Category {
    fn new(name: String) -> Self {
        Self {
            name,
            entries: vec![],
        }
    }

    // TODO(Compiler) add a "priority" to entries and sort according to that?
    fn add_or_replace_entry(&mut self, entry: LibraryEntry) {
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

    fn entry_id(tab: &str, category: &str, name: &str) -> LibraryEntryId {
        LibraryEntryId {
            library: Library::Shipped,
            tab: tab.into(),
            category: category.into(),
            name: name.into(),
        }
    }

    fn library() -> SceneLibrary {
        SceneLibrary::new("nodes").unwrap()
    }

    /// An entry's inputs *are* the slots its format declares, so an input the
    /// format gives no slot to is simply absent - there is no second list
    /// filtering it out.
    #[test]
    fn an_entrys_inputs_are_its_interfaces() {
        let mut lib = library();
        let id = entry_id("2D", "Test", "post");
        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();

        let inputs = &lib.find(&id).unwrap().interface().inputs;
        let ids: Vec<&str> = inputs
            .iter()
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(ids, vec!["input_image", "render_size"]);
        assert_eq!(
            Some(&inputs[0].contract.slot_type()),
            DataType::COLOR_IMAGE.as_slot()
        );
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
        // Its render size alone.
        assert_eq!(lib.find(&id).unwrap().interface().inputs.len(), 1);

        lib.add_or_replace_isf(&id, POST_PROCESS_ISF.into())
            .unwrap();
        assert_eq!(lib.find(&id).unwrap().interface().inputs.len(), 2);
        assert_eq!(
            lib.entries().filter(|entry| entry.id == id).count(),
            1,
            "replaced, not duplicated"
        );
    }

    /// A shader saved mid-edit must be rejected rather than listed as an
    /// entry with no pins, which the editor would draw and the user would wire up.
    #[test]
    fn an_entry_that_does_not_parse_is_rejected() {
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
            LibraryEntry::read_isf_beside(lib.root(Library::Shipped).unwrap(), &id, GENERATOR_ISF)
                .unwrap();
        lib.add_or_replace_entry(same);
        assert_eq!(lib.revision(), revision);

        let (changed, _) = LibraryEntry::read_isf_beside(
            lib.root(Library::Shipped).unwrap(),
            &id,
            POST_PROCESS_ISF,
        )
        .unwrap();
        lib.add_or_replace_entry(changed);
        assert_ne!(lib.revision(), revision);
        assert_eq!(lib.find(&id).unwrap().interface().inputs.len(), 2);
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
    fn removing_an_unknown_entry_keeps_the_revision() {
        let mut lib = library();
        lib.add_or_replace_isf(&entry_id("2D", "Test", "node"), GENERATOR_ISF.into())
            .unwrap();
        let revision = lib.revision();
        lib.remove_entry(&entry_id("2D", "Test", "missing"));
        assert_eq!(lib.revision(), revision);
    }

    /// A fresh load makes a category only from its entries.
    #[test]
    fn removing_the_last_entry_of_a_category_removes_the_category() {
        let mut lib = library();
        let kept = entry_id("2D", "Kept", "node");
        let removed = entry_id("2D", "Emptied", "node");
        lib.add_or_replace_isf(&kept, GENERATOR_ISF.into()).unwrap();
        lib.add_or_replace_isf(&removed, GENERATOR_ISF.into())
            .unwrap();
        lib.remove_entry(&removed);
        let categories: Vec<&str> = lib.tabs()[0]
            .categories
            .iter()
            .map(|category| category.name.as_str())
            .collect();
        assert_eq!(categories, vec!["Kept"]);

        lib.remove_entry(&kept);
        assert!(lib.tabs().iter().all(|tab| tab.name != "2D"));
    }

    /// A library lists the built-in scenes from the start, in the tab their
    /// definitions name, and a project's copy of one reads no file.
    #[test]
    fn a_library_lists_the_built_in_scenes() {
        let lib = library();
        for scene in built_in_scenes() {
            let entry = lib.find(&LibraryEntryId::built_in(scene)).unwrap();
            assert!(lib.tabs().iter().any(|tab| tab.name == scene.tab));
            assert_eq!(entry.source().files_by_name().count(), 0);
        }
    }

    #[test]
    fn find_returns_none_for_unknown_id() {
        assert!(library().find(&entry_id("2D", "Test", "missing")).is_none());
    }

    #[test]
    fn add_two_entries_in_same_category_keeps_them_sorted() {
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

    fn shown(lib: &SceneLibrary) -> Vec<LibraryEntryId> {
        lib.entries().map(|entry| entry.id.clone()).collect()
    }

    /// The user's entry hides the shipped one at the same place, which stays
    /// findable - a project's copy still names it - and shows again once the
    /// user's goes, whatever order the two arrive in.
    #[test]
    fn a_user_entry_shadows_a_shipped_one_at_the_same_place() {
        let shipped = entry_id("2D", "Test", "node");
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
        let id = LibraryEntryId::from_path(&path, Library::Shipped, &root).unwrap();
        assert_eq!(id.tab, "2D");
        assert_eq!(id.category, "Test ISF");
        assert_eq!(id.name, "coco.fs");
    }

    #[test]
    fn entry_id_errors_if_path_not_under_root() {
        let root = PathBuf::from("/tmp/nodes");
        let path = PathBuf::from("/elsewhere/foo.fs");
        assert!(LibraryEntryId::from_path(&path, Library::Shipped, &root).is_err());
    }

    #[test]
    fn entry_id_errors_if_depth_wrong() {
        let root = PathBuf::from("/tmp/nodes");
        // Only two components (tab/name) - missing category layer.
        let path = PathBuf::from("/tmp/nodes/2D/coco.fs");
        assert!(LibraryEntryId::from_path(&path, Library::Shipped, &root).is_err());
    }

    /// A particle rule file is an entry like a scene's, its pins its inputs
    /// and its `drive_<role>` toggles.
    #[test]
    fn a_particle_rule_file_is_an_entry() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Particles").join("Forces");
        std::fs::create_dir_all(&folder).unwrap();
        let rule = r#"
```json5
{ inputs: [{id: "strength", type: {kind: "Number"}, default: 1}] }
```

```wgsl
struct EvolveIn { velocity: Vec }
struct EvolveOut { velocity: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.velocity * strength()); }
```
"#;
        std::fs::write(folder.join("damp.clbparticlerule"), rule).unwrap();
        let id = entry_id("Particles", "Forces", "damp.clbparticlerule");
        let (entry, _) = LibraryEntry::read(root.path(), &id).unwrap();
        assert_eq!(
            entry.source().entry_kind(),
            coollab_formats::EntryKind::Rule
        );
        let inputs: Vec<&str> = (entry.interface().inputs.iter())
            .map(|input| input.contract.id.as_str())
            .collect();
        assert_eq!(inputs, ["strength", "drive_velocity"]);
    }

    /// An edited vertex shader is a new version of its scene, so a project's
    /// copy of it offers the update.
    #[test]
    fn the_version_hash_covers_the_vertex_shader() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("2D").join("Test");
        std::fs::create_dir_all(&folder).unwrap();
        let id = entry_id("2D", "Test", "a.fs");
        let hash = || {
            let (entry, _) =
                LibraryEntry::read_isf_beside(root.path(), &id, GENERATOR_ISF).unwrap();
            entry.version_hash()
        };
        let without = hash();
        std::fs::write(folder.join("a.vs"), "void main() {}").unwrap();
        let with = hash();
        std::fs::write(folder.join("a.vs"), "void main() { }").unwrap();
        assert_ne!(with, without);
        assert_ne!(hash(), with);
    }
}
