use crate::command::commands::{Placing, SceneToRun, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, Edit, NodeId, UiNodeKind};
use crate::placeable;
use coollab_formats::fits_in_place_of_default;
use coollab_scenes::SceneLibrary;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{FunctionSlot, InputSlot, Interface, SlotId};
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// Pick the scene a node calls for one of its function slots, or places into
/// one of its inputs placing a function while nothing is wired into it (an
/// Outline's shape, a Disk until another is picked), from the library or
/// among the project's scenes: one whose inputs and outputs fit it. The node
/// recompiles.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickScene {
    pub node: NodeId,
    /// The function slot's or the input's id, as its scene declares it.
    pub slot: String,
    pub scene: SceneToRun,
}

impl Command for PickScene {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let slot = SlotId::new(&self.slot)?;
        let scene = self.scene.scene(ctx)?;
        let mut kind = ctx
            .document
            .node(self.node)
            .with_internal_context(|| format!("picking a scene for node {}", self.node))?
            .payload
            .kind()
            .clone();
        let UiNodeKind::Scene(call) = &mut kind else {
            return Err(internal_error!(
                "picking a scene for node {}, which places no scene",
                self.node
            ));
        };
        call.picks.insert(slot, scene);
        ctx.apply(Edit::SetKind {
            id: self.node,
            kind,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let node = &node.payload;
        let function_slot = (node.function_slots()).find(|slot| slot.id.as_str() == self.slot);
        let function_input =
            (node.function_inputs()).find(|input| input.contract.id.as_str() == self.slot);
        if function_slot.is_none() && function_input.is_none() {
            return Availability::unavailable(format!(
                "node {} has no function slot nor input placing a function \"{}\" to pick a scene for",
                self.node, self.slot
            ));
        }
        let Some(interface) = self.scene.interface(ctx) else {
            return self.scene.require(ctx);
        };
        let does_not_fit = || format!("{} does not fit \"{}\"", self.scene.name(), self.slot);
        let fits = match (function_slot, function_input, node.interface()) {
            (Some(slot), _, _) => (slot.constraint)
                .fit(interface, node.bound_types())
                .with_context(does_not_fit)
                .map(|_| ()),
            (None, Some(input), Some(holder)) => {
                if fits_in_place_of_default(interface, holder, input) {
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

/// The scenes `slot`, a function slot of the UiNode `id`, may be given,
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
    slot: &FunctionSlot,
) -> Vec<(String, SceneToRun)> {
    let Some(node) = document.node(id) else {
        return Vec::new();
    };
    sorted_by_fit(document, library, id, |interface| {
        (slot.constraint)
            .fit(interface, node.payload.bound_types())
            .ok()
    })
}

/// The scenes `input`, an input of the UiNode `id` placing a function while
/// nothing is wired into it, may be given in place of its default, each by
/// its name, by name: those that fit it ([`fits_in_place_of_default`]),
/// among the entries [`scenes_fitting`] lists.
pub fn scenes_fitting_input(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    input: &InputSlot,
) -> Vec<(String, SceneToRun)> {
    let Some(holder) = document.node(id).and_then(|node| node.payload.interface()) else {
        return Vec::new();
    };
    sorted_by_fit(document, library, id, |interface| {
        fits_in_place_of_default(interface, holder, input).then_some(())
    })
}

/// The scenes a UiNode placed into the scene of the UiNode `id` may run, each by its name, for
/// which `fit_of` gives a fit: those fitting closest first, then by name.
fn sorted_by_fit<Fit: Ord + Copy>(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    fit_of: impl Fn(&Interface) -> Option<Fit>,
) -> Vec<(String, SceneToRun)> {
    let Some(into) = document.scene_of(id) else {
        return Vec::new();
    };
    // Sorted by name already: a stable sort keeps it within each fit.
    let mut fitting: Vec<(Fit, String, SceneToRun)> = placeable::entries(document, library, into)
        .into_iter()
        .filter(|entry| entry.placeable_here.is_ok())
        .filter_map(|entry| {
            let fit = fit_of(entry.interface.as_deref()?)?;
            match entry.placing {
                Placing::Scene(scene) => Some((fit, entry.name.to_owned(), scene)),
                Placing::Pack(_) | Placing::Intrinsic(_) => None,
            }
        })
        .collect();
    fitting.sort_by_key(|(fit, _, _)| *fit);
    (fitting.into_iter())
        .map(|(_, name, scene)| (name, scene))
        .collect()
}
