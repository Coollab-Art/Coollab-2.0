//! The scenes a pick may take: those of [`super::entries`] fitting the input picked for.

use crate::command::commands::{Placing, SceneToRun};
use crate::document::{Document, NodeId};
use coollab_formats::{DefaultFunctions, fits_in_place_of_default};
use coollab_scenes::SceneLibrary;
use slots::{FunctionSignature, InputSlot, Interface, LibraryEntryId};
use utils::{Error, OptionExt, Result};

/// A scene a pick may take: its name, the scene, and why placing it there is refused, if it is
/// (`placeable::Entry::placeable_here`) - one placing the scene it is placed into.
#[derive(Debug, Clone)]
pub struct FittingScene {
    pub name: String,
    pub scene: SceneToRun,
    pub refused: Option<Error>,
}

/// The scenes an input of the UiNode `id` calling them as functions of `signature` may be given,
/// sorted by name: what the nodes menu offers for the UiNode's scene
/// (`placeable::entries`) that fits it - a library entry at its current version, never an older
/// copy. Fit at the types the UiNode is bound to now: a Table not wired yet lets any scene
/// reading single values in.
pub fn scenes_fitting(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    signature: &FunctionSignature,
) -> Vec<FittingScene> {
    let Some(node) = document.node(id) else {
        return Vec::new();
    };
    fitting_scenes(document, library, id, |_, interface| {
        signature.fit(interface, node.payload.bound_types()).is_ok()
    })
}

/// The scenes that fit `input`, an input of the UiNode `id` placing a function while nothing is
/// wired into it, in place of its default ([`fits_in_place_of`]), sorted by name.
pub fn scenes_fitting_input(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    input: &InputSlot,
) -> Vec<FittingScene> {
    let Some(holder) = document.entry_interface(id) else {
        return Vec::new();
    };
    fitting_scenes(document, library, id, |scene, _| {
        fits_in_place_of(document, library, scene, holder, input)
    })
}

/// Whether `scene` fits the input `input` of a scene of `holder` in place of its default
/// ([`fits_in_place_of_default`]), its own role inputs placing their defaults as the compile
/// places them: the project's copies for a scene of the project, the library's entries for an
/// entry it holds no copy of yet.
pub(crate) fn fits_in_place_of(
    document: &Document,
    library: &SceneLibrary,
    scene: &SceneToRun,
    holder: &Interface,
    input: &InputSlot,
) -> bool {
    match scene {
        SceneToRun::Scene(scene) => {
            fits_in_place_of_default(&document.entries().scenes, scene, holder, input)
        }
        SceneToRun::Library(entry) => {
            fits_in_place_of_default(&LibraryDefaults(library), entry, holder, input)
        }
    }
}

/// The library's entries, each role input placing the entry its interface names: what an entry
/// the project holds no copy of places.
struct LibraryDefaults<'a>(&'a SceneLibrary);

impl DefaultFunctions for LibraryDefaults<'_> {
    type Id = LibraryEntryId;

    fn interface_of(&self, id: &LibraryEntryId) -> Result<&Interface> {
        let entry =
            (self.0.find(id)).with_context(|| format!("the library holds no entry '{id}'"))?;
        Ok(entry.interface())
    }

    fn default_of(&self, _: &LibraryEntryId, input: &InputSlot) -> Option<LibraryEntryId> {
        input.default_entry().cloned()
    }
}

/// The scenes a UiNode placed into the scene of the UiNode `id` may run that `fits`, given each
/// with its interface, says fit, sorted by name: those refused there too, with why.
fn fitting_scenes(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    fits: impl Fn(&SceneToRun, &Interface) -> bool,
) -> Vec<FittingScene> {
    let Some(into) = document.scene_of(id) else {
        return Vec::new();
    };
    // Sorted by name already.
    (super::entries(document, library, into).into_iter())
        .filter_map(|entry| {
            let Placing::Scene(scene) = entry.placing else {
                return None;
            };
            fits(&scene, entry.interface.as_deref()?).then(|| FittingScene {
                name: entry.name.to_owned(),
                scene,
                refused: entry.placeable_here.err(),
            })
        })
        .collect()
}
