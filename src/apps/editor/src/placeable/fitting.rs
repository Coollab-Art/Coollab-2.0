//! The scenes a pick may take: those of [`super::entries`] fitting the input picked for.

use crate::command::commands::{Placing, SceneToRun};
use crate::document::{Document, FunctionInput, NodeId, TakesAFunction};
use coollab_formats::{DefaultFunctions, fits_in_place_of_default};
use coollab_scenes::{SceneLibrary, grouped_archetype};
use slots::{Archetype, Dimension, InputSlot, Interface, LibraryEntryId};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// A scene a pick may take: its name, the scene, and why placing it there is refused, if it is
/// (`placeable::Entry::placeable_here`) - one placing the scene it is placed into.
#[derive(Debug, Clone)]
pub struct FittingScene {
    pub name: String,
    pub scene: SceneToRun,
    pub refused: Option<Error>,
}

impl FunctionInput<'_> {
    /// The scenes it may be given, sorted by name: what the nodes menu offers for its UiNode's
    /// scene (`placeable::entries`) that fits it ([`Self::fit`]) - a library entry at its current
    /// version, never an older copy.
    pub fn fitting_scenes(&self, document: &Document, library: &SceneLibrary) -> Vec<FittingScene> {
        fitting_scenes(document, library, self.node, |scene, interface| {
            self.fit(document, library, scene, interface).is_ok()
        })
    }

    /// Whether `scene`, of `interface`, fits it, why not otherwise: called on each row, at the
    /// types its UiNode is bound to now - a Table not wired yet lets any scene reading single
    /// values in -, or in place of its default ([`fits_in_place_of`]).
    pub fn fit(
        &self,
        document: &Document,
        library: &SceneLibrary,
        scene: &SceneToRun,
        interface: &Interface,
    ) -> Result<()> {
        match &self.takes {
            TakesAFunction::CalledOnEachRow { bound } => {
                (self.slot.contract.verify_called_on_rows(interface, bound)).map(|_| ())
            }
            TakesAFunction::InPlaceOfDefault { holder, dimension } => {
                if fits_in_place_of(document, library, scene, holder, *dimension, self.slot) {
                    Ok(())
                } else {
                    Err(user_error!("it does not fit in place of its default"))
                }
            }
        }
        .with_context(|| format!("{} does not fit \"{}\"", scene.name(), self.id()))
    }
}

/// Whether `scene` fits the input `input` of a scene of `holder`, placed in `dimension`, in place
/// of its default ([`fits_in_place_of_default`]), its own pickers placing their defaults as
/// the compile places them: the project's copies for a scene of the project, the library's
/// entries for an entry it holds no copy of yet.
fn fits_in_place_of(
    document: &Document,
    library: &SceneLibrary,
    scene: &SceneToRun,
    holder: &Interface,
    dimension: Dimension,
    input: &InputSlot,
) -> bool {
    match scene {
        SceneToRun::Scene(scene) => {
            fits_in_place_of_default(&document.entries().scenes, scene, holder, input, dimension)
        }
        SceneToRun::Library(entry) => {
            fits_in_place_of_default(&LibraryDefaults(library), entry, holder, input, dimension)
        }
    }
}

/// The library's entries, each picker placing the entry its interface names: what an entry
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
/// The scenes implementing `archetype`'s group that the UiNode `id` may place in place of its own
/// (`coollab_scenes::grouped_archetype`): what its dropdown offers.
pub fn implementations(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    archetype: Archetype,
) -> Vec<FittingScene> {
    fitting_scenes(document, library, id, |_, interface| {
        grouped_archetype(interface) == Some(archetype)
    })
}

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
