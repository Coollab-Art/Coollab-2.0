use crate::command::commands::{Placing, SceneToRun, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, Edit, NodeId, push_placed_for};
use crate::placeable;
use coollab_formats::ui_graph::owned_id;
use coollab_formats::{DefaultFunctions, fits_in_place_of_default};
use coollab_scenes::SceneLibrary;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{FunctionSignature, InputSlot, Interface, LibraryEntryId, SlotId};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// Pick the scene a node calls for one of its inputs taking a scene as a function, or places into
/// one of its inputs placing a function while nothing is wired into it (an
/// Outline's shape, a Disk until another is picked), from the library or
/// among the project's scenes: one whose inputs and outputs fit it. The node
/// recompiles.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickScene {
    pub node: NodeId,
    /// The input's id, as its scene declares it.
    pub slot: String,
    pub scene: SceneToRun,
}

impl Command for PickScene {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let slot = SlotId::new(&self.slot)?;
        let scene = self.scene.scene(ctx)?;
        let picked = owned_id(self.node, &slot, scene);
        let replaced = ctx.document.owned_at(self.node, &slot);
        if replaced == Some(picked) {
            return Ok(CommandOutput::Nothing.into());
        }
        let owner = (ctx.document.node(self.node))
            .with_internal_context(|| format!("picking a scene for node {}", self.node))?;
        if owner.payload.kind().entry_placed().is_none() {
            return Err(internal_error!(
                "picking a scene for node {}, which places neither a scene nor a rule",
                self.node
            ));
        }
        let pos = owner.pos;
        let in_scene = (ctx.document.scene_of(self.node))
            .with_internal_context(|| format!("node {} is in no scene", self.node))?;
        // The UiNode it replaces goes with the ones it owns, which the document's convergence
        // removes once they are orphans; the scene picked comes with its own defaults.
        if let Some(replaced) = replaced {
            ctx.apply(Edit::RemoveNode(replaced))?;
        }
        let mut edits = Vec::new();
        push_placed_for(
            &mut edits,
            ctx.document.compilable_scenes(),
            (in_scene, pos),
            (self.node, &slot),
            (picked, scene),
            BTreeMap::new(),
        )?;
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let node = &node.payload;
        let function_signature = (node.function_inputs())
            .find(|(slot, _)| slot.contract.id.as_str() == self.slot)
            .map(|(_, signature)| signature);
        let function_input = (ctx
            .document
            .inputs_placing_a_function(self.node)
            .into_iter())
        .find(|input| input.contract.id.as_str() == self.slot);
        if function_signature.is_none() && function_input.is_none() {
            return Availability::unavailable(format!(
                "node {} has no input taking or placing a function \"{}\" to pick a scene for",
                self.node, self.slot
            ));
        }
        let Some(interface) = self.scene.scene_interface(ctx) else {
            return self.scene.require(ctx);
        };
        let does_not_fit = || format!("{} does not fit \"{}\"", self.scene.name(), self.slot);
        let fits = match (
            function_signature,
            function_input,
            ctx.document.entry_interface(self.node),
        ) {
            (Some(signature), _, _) => signature
                .fit(interface, node.bound_types())
                .with_context(does_not_fit)
                .map(|_| ()),
            (None, Some(input), Some(holder)) => {
                if fits_in_place_of(ctx.document, ctx.library, &self.scene, holder, input) {
                    Ok(())
                } else {
                    Err(user_error!("{}", does_not_fit()))
                }
            }
            (None, _, _) => Err(internal_error!(
                "node {} has an input \"{}\" but no interface",
                self.node,
                self.slot
            )),
        };
        match fits.fix("pick one of the scenes its dropdown lists") {
            Ok(()) => Availability::Available,
            Err(error) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        format!("Pick {} for {}", self.scene.name(), self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for PickScene {
    const RISK: Risk = Risk::Undoable;
}

/// The scenes an input of the UiNode `id` calling them as functions of `signature` may be given,
/// each by its name, those fitting it closest first, then by name
/// ([`slots::FunctionFit`]): what the nodes menu offers for the
/// UiNode's scene (`placeable::entries`) that fits it - a library entry at
/// its current version, never an older copy. Fit at the types the UiNode is
/// bound to now: a Table not wired yet lets any scene reading single values
/// in.
pub fn scenes_fitting(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    signature: &FunctionSignature,
) -> Vec<(String, SceneToRun)> {
    let Some(node) = document.node(id) else {
        return Vec::new();
    };
    sorted_by_fit(document, library, id, |_, interface| {
        (signature.fit(interface, node.payload.bound_types()).ok()).map(|(fit, _)| fit)
    })
}

/// The scenes that fit `input`, an input of the UiNode `id` placing a function while nothing is
/// wired into it, in place of its default ([`fits_in_place_of`]), each with its name, sorted by
/// name.
pub fn scenes_fitting_input(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    input: &InputSlot,
) -> Vec<(String, SceneToRun)> {
    let Some(holder) = document.entry_interface(id) else {
        return Vec::new();
    };
    sorted_by_fit(document, library, id, |scene, _| {
        fits_in_place_of(document, library, scene, holder, input).then_some(())
    })
}

/// Whether `scene` fits the input `input` of a scene of `holder` in place of its default
/// ([`fits_in_place_of_default`]), its own role inputs placing their defaults as the compile
/// places them: the project's copies for a scene of the project, the library's entries for an
/// entry it holds no copy of yet.
fn fits_in_place_of(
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

/// The scenes a UiNode placed into the scene of the UiNode `id` may run, each by its name, for
/// which `fit_of`, given each with its interface, gives a fit: those fitting closest first, then
/// by name.
fn sorted_by_fit<Fit: Ord + Copy>(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    fit_of: impl Fn(&SceneToRun, &Interface) -> Option<Fit>,
) -> Vec<(String, SceneToRun)> {
    let Some(into) = document.scene_of(id) else {
        return Vec::new();
    };
    // Sorted by name already: a stable sort keeps it within each fit.
    let mut fitting: Vec<(Fit, String, SceneToRun)> = placeable::entries(document, library, into)
        .into_iter()
        .filter(|entry| entry.placeable_here.is_ok())
        .filter_map(|entry| {
            let Placing::Scene(scene) = entry.placing else {
                return None;
            };
            let fit = fit_of(&scene, entry.interface.as_deref()?)?;
            Some((fit, entry.name.to_owned(), scene))
        })
        .collect();
    fitting.sort_by_key(|(fit, _, _)| *fit);
    (fitting.into_iter())
        .map(|(_, name, scene)| (name, scene))
        .collect()
}
