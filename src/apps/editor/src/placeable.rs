//! Every entry a UiNode can be placed from, wherever it comes from - the
//! library, the project, the scene's own Inputs, Outputs and Values - as
//! one list. A library entry is offered at its current version only:
//! placing it reuses the project's copy of that version, and a copy of an
//! older one only serves the UiNodes already placing it.

use crate::command::commands::{Placing, SceneToRun};
use crate::document::{Document, SceneId};
use coollab_formats::input_output_entries;
use coollab_scenes::{EntrySpot, SceneLibrary, input_output_spot};
use scene_format::EntryMetadata;
use slots::Interface;
use std::borrow::Cow;
use std::sync::Arc;
use utils::Result;

/// The metadata of an entry no file describes: a scene's own Inputs,
/// Outputs and Values.
static NO_METADATA: EntryMetadata = EntryMetadata {
    categories: Vec::new(),
    keywords: Vec::new(),
    description: None,
};

/// An entry as the menus offer it, borrowed from the library or the
/// document it comes from.
pub struct PlaceableEntry<'a> {
    pub placing: Placing,
    pub name: &'a str,
    /// Its pins, when they load.
    pub interface: Option<Arc<Interface>>,
    pub metadata: &'a EntryMetadata,
    /// Where the menus list it.
    pub spots: Cow<'a, [EntrySpot]>,
    /// Why the scene it is offered for can't hold it, if it can't.
    pub placeable_here: Result<()>,
}

impl PlaceableEntry<'_> {
    /// Whether the project holds it as its own: a scene the user made or a
    /// file they brought in, never a library copy.
    pub fn is_the_project_s(&self) -> bool {
        matches!(self.placing, Placing::Scene(SceneToRun::Scene(_)))
    }
}

/// Every entry a UiNode of the authored scene `into` could be placed from,
/// sorted by name: the library's, the project's own, and the scene's own
/// Inputs, Outputs and Values - each saying whether `into` may hold it.
pub fn entries<'a>(
    document: &'a Document,
    library: &'a SceneLibrary,
    into: SceneId,
) -> Vec<PlaceableEntry<'a>> {
    let mut entries: Vec<PlaceableEntry> = (library.entries().iter())
        .map(|entry| PlaceableEntry {
            placing: Placing::from(entry.id.clone()),
            name: entry.id.display_name(),
            interface: Some(entry.interface().clone()),
            metadata: entry.metadata(),
            spots: Cow::Borrowed(entry.spots()),
            placeable_here: document
                .verify_may_place_entry_of_kind(into, entry.source().entry_kind()),
        })
        .collect();
    entries.extend(project_entries(document, into));
    entries.extend(input_output_entries().iter().map(|entry| {
        PlaceableEntry {
            placing: Placing::InputOutput(entry.id.clone()),
            name: &entry.name,
            interface: (entry.kind.own_interface())
                .and_then(|interface| interface.ok())
                .map(Arc::new),
            metadata: &NO_METADATA,
            spots: Cow::Owned(input_output_spot(&entry.kind).into_iter().collect()),
            placeable_here: document.verify_may_hold(into, &entry.kind),
        }
    }));
    entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
    entries
}

/// The project's own entries: the scenes the user made and what they brought
/// in, never a copy of a library entry, which the library's entry stands for.
fn project_entries(document: &Document, into: SceneId) -> Vec<PlaceableEntry<'_>> {
    let placements = document.placements();
    let authored = document.authored_scenes().map(|(id, scene, _)| (id, scene));
    let brought_in =
        (document.copies_and_tables()).filter(|(_, scene)| scene.is_listed_in_project());
    authored
        .chain(brought_in)
        .map(|(id, scene)| PlaceableEntry {
            placing: Placing::Scene(SceneToRun::Scene(id)),
            name: scene.name(),
            interface: document.placed_interface(id),
            metadata: scene.metadata(),
            spots: (document.entries().spots.get(&id))
                .map_or(Cow::Owned(Vec::new()), |spots| Cow::Borrowed(spots)),
            placeable_here: document.verify_may_place_project_entry(into, id, &placements),
        })
        .collect()
}
