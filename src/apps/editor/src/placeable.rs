//! Every entry a UiNode can be placed from, wherever it comes from - the
//! library, the project, the scene's own Inputs, Outputs and Values - as
//! one list. A library entry is offered at its current version only:
//! placing it reuses the project's copy of that version, and a copy of an
//! older one only serves the UiNodes already placing it.

use crate::command::commands::{Placing, SceneToRun};
use crate::document::{Document, NodeId, SceneId, WirePlug};
use crate::node_graph::{DanglingWire, NodesMenuContext};
use coollab_formats::input_output_entries;
use coollab_scenes::{EntrySpot, SceneLibrary, input_output_spot};
use egui_noodle::{InPin, OutPin};
use scene_format::EntryMetadata;
use slots::{Interface, SlotId};
use std::borrow::Cow;
use std::sync::Arc;
use utils::{Error, Result, user_error};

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

    /// Whether it fits what the menu was opened for, and the pins of it that
    /// would be wired ([`fit`]); why not otherwise, its scene refusing it
    /// first.
    pub fn fit(&self, document: &Document, context: &NodesMenuContext) -> Fit {
        if let Err(error) = &self.placeable_here {
            return Fit::DoesNotFit(error.clone());
        }
        match &self.interface {
            Some(interface) => fit(document, interface, context),
            None => Fit::DoesNotFit(
                user_error!("the pins of {} do not load", self.name)
                    .fix("fix its file, then update it from the file"),
            ),
        }
    }
}

/// Whether an entry fits what the nodes menu was opened for.
#[derive(Clone, Debug)]
pub enum Fit {
    /// The pins of it that would be wired: the inputs accepting a dragged
    /// output, in order - a transition's From and To both, for the user to
    /// pick - and the output plugging into a dragged input.
    Fits {
        inputs: Vec<SlotId>,
        output: Option<SlotId>,
    },
    DoesNotFit(Error),
}

/// Whether a UiNode of `interface`, not placed yet, fits `context`: what is
/// wired is what plugs ([`WirePlug::plugs`]), a dragged output into one of
/// its main inputs, one of its main outputs into a dragged input, both when
/// inserted into a wire. An archetype's main inputs are each offered; with no
/// archetype, only the first accepting one.
pub fn fit(document: &Document, interface: &Interface, context: &NodesMenuContext) -> Fit {
    let fits = |inputs, output| Fit::Fits { inputs, output };
    let result = match context {
        NodesMenuContext::Place => Ok(fits(Vec::new(), None)),
        NodesMenuContext::CompleteWire(DanglingWire::FromOutput(from)) => {
            inputs_accepting(document, interface, *from).map(|inputs| fits(inputs, None))
        }
        NodesMenuContext::CompleteWire(DanglingWire::ToInput(to)) => {
            output_plugging(document, interface, *to).map(|output| fits(Vec::new(), Some(output)))
        }
        NodesMenuContext::InsertIntoWire(wire) => inputs_accepting(document, interface, wire.from)
            .and_then(|inputs| {
                let output = output_plugging(document, interface, wire.to)?;
                Ok(fits(inputs, Some(output)))
            }),
    };
    result.unwrap_or_else(Fit::DoesNotFit)
}

/// Whether a wire may be drawn along `plug` for an entry offered: it plugs,
/// or its other end is not known yet, so nothing refuses it.
fn accepts(plug: &WirePlug) -> bool {
    plug.plugs() || matches!(plug, WirePlug::Unknown)
}

/// The main inputs of `interface` accepting `from`: every one of an
/// archetype's, the first one with none; why none does otherwise.
fn inputs_accepting(
    document: &Document,
    interface: &Interface,
    from: OutPin<NodeId>,
) -> Result<Vec<SlotId>> {
    let candidates = interface.main_inputs();
    let mut first_refusal = None;
    let mut accepting = Vec::new();
    for input in &candidates {
        let plug = document.plug_into_unplaced(from, interface, input);
        match accepts(&plug) {
            true => accepting.push(input.contract.id.clone()),
            false => {
                if let WirePlug::Refused { error, .. } = plug {
                    first_refusal.get_or_insert(error);
                }
            }
        }
        if !accepting.is_empty() && interface.archetype().is_none() {
            break;
        }
    }
    match accepting.is_empty() {
        false => Ok(accepting),
        true => Err(first_refusal.unwrap_or_else(|| {
            user_error!("it takes no wire").fix("place it, then wire what it takes")
        })),
    }
}

/// The first main output of `interface` plugging into `to`; why none does
/// otherwise.
fn output_plugging(
    document: &Document,
    interface: &Interface,
    to: InPin<NodeId>,
) -> Result<SlotId> {
    let mut first_refusal = None;
    for output in interface.main_outputs() {
        match document.plug_unplaced_into(output, to) {
            plug if accepts(&plug) => return Ok(output.contract.id.clone()),
            WirePlug::Refused { error, .. } => {
                first_refusal.get_or_insert(error);
            }
            _ => {}
        }
    }
    Err(first_refusal
        .unwrap_or_else(|| user_error!("it gives nothing").fix("place it beside the wire")))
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
