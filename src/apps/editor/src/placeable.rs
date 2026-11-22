//! Every entry a UiNode can be placed from, wherever it comes from - the
//! library, the project, the scene's own Inputs, Outputs and Values - as
//! one list: what the nodes menu lays out and searches, and what a function
//! slot's dropdown offers. A library entry is offered at its current version
//! only: placing it reuses the project's copy of that version, and a copy of
//! an older one only serves the UiNodes already placing it.

use crate::command::commands::{Placing, SceneToRun};
use crate::document::{Document, SceneId};
use coollab_formats::{RuleId, UiNodeKind, input_output_entries, rule_pins};
use coollab_scenes::{EntrySpot, GroupBox, MainTab, ParticleBox, SceneLibrary};
use scene_format::EntryMetadata;
use slots::Interface;
use std::borrow::Cow;
use std::sync::Arc;
use utils::Result;

/// An entry as the menus offer it.
pub struct PlaceableEntry {
    pub placing: Placing,
    pub name: String,
    /// Its pins, when they load.
    pub interface: Option<Arc<Interface>>,
    pub metadata: EntryMetadata,
    /// Where the menus list it.
    pub spots: Vec<EntrySpot>,
    /// Whether the project holds it as its own: a scene the user made or a
    /// file they brought in, never a library copy.
    pub owned_by_project: bool,
    /// Why the scene it is offered for can't hold it, if it can't: the tabs
    /// leave it out, a search shows it greyed out.
    pub placeable_here: Result<()>,
}

/// Every entry a UiNode of the authored scene `into` could be placed from:
/// the library's, the project's own, and the scene's own Inputs, Outputs and
/// Values - each saying whether `into` may hold it.
pub fn entries(document: &Document, library: &SceneLibrary, into: SceneId) -> Vec<PlaceableEntry> {
    let mut entries: Vec<PlaceableEntry> = (library.entries().iter())
        .map(|entry| PlaceableEntry {
            placing: Placing::from(entry.id.clone()),
            name: entry.id.display_name().to_owned(),
            interface: Some(entry.interface().clone()),
            metadata: entry.metadata(),
            spots: entry.spots().to_vec(),
            owned_by_project: false,
            placeable_here: document.verify_may_hold_entry_of(into, entry.source().entry_kind()),
        })
        .collect();
    entries.extend(project_entries(document, into));
    entries.extend(input_output_entries().iter().map(|entry| {
        PlaceableEntry {
            placing: Placing::InputOutput(entry.id.clone()),
            name: entry.name.clone(),
            interface: (entry.kind.own_interface())
                .and_then(|interface| interface.ok())
                .map(Arc::new),
            metadata: EntryMetadata::default(),
            spots: input_output_spot(&entry.kind).into_iter().collect(),
            owned_by_project: false,
            placeable_here: document.verify_may_hold(into, &entry.kind),
        }
    }));
    entries
}

/// The project's own entries: the scenes the user made and what they brought
/// in, never a copy of a library entry, which the library's entry stands for.
fn project_entries<'a>(
    document: &'a Document,
    into: SceneId,
) -> impl Iterator<Item = PlaceableEntry> + 'a {
    let authored = document.authored_scenes().map(|(id, scene, _)| (id, scene));
    let brought_in =
        (document.copies_and_tables()).filter(|(_, scene)| scene.is_listed_in_project());
    authored
        .chain(brought_in)
        .map(move |(id, scene)| PlaceableEntry {
            placing: Placing::Scene(SceneToRun::Scene(id)),
            name: scene.name().to_owned(),
            interface: project_interface(document, id)
                .map(|interface| Arc::new(interface.into_owned())),
            metadata: scene.metadata().clone(),
            spots: (document.entries().spots.get(&id).cloned()).unwrap_or_default(),
            owned_by_project: true,
            placeable_here: document.verify_may_place(into, id),
        })
}

/// The pins of a UiNode placing the project's entry `id`: a scene's
/// interface, a rule's pins in the first dimension it compiles in.
fn project_interface(document: &Document, id: SceneId) -> Option<Cow<'_, Interface>> {
    if let Some(interface) = document.interface(id) {
        return Some(Cow::Borrowed(interface));
    }
    let rule = document.entries().rules.get(&RuleId::of_entry(id))?;
    let rule = rule.reflected.as_ref().ok()?;
    let dimension = rule.dimensions().next()?;
    rule_pins(rule, dimension).map(Cow::Owned)
}

/// Where the menus list a scene's own UiNode of `kind`: its Inputs, Outputs
/// and Values with the Inputs & Outputs, a particle scene's Tables of
/// particles with the spawners.
fn input_output_spot(kind: &UiNodeKind) -> Option<EntrySpot> {
    let (main_tab, group_box) = match kind {
        UiNodeKind::Input(_) | UiNodeKind::InheritedInput(_) => {
            (MainTab::InputsAndOutputs, GroupBox::Inputs)
        }
        UiNodeKind::Output(_) => (MainTab::InputsAndOutputs, GroupBox::Outputs),
        UiNodeKind::Value(_) => (MainTab::InputsAndOutputs, GroupBox::Values),
        UiNodeKind::TableOfParticles(_) => {
            (MainTab::Particles, GroupBox::Particles(ParticleBox::Spawn))
        }
        UiNodeKind::Scene(_) | UiNodeKind::Rule(_) => return None,
    };
    Some(EntrySpot {
        main_tab,
        secondary_tab: None,
        group_box: Some(group_box),
    })
}
