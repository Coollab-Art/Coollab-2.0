use crate::command::commands::{Placing, SceneToRun, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, Edit, NodeId, UiNodeKind};
use crate::placeable;
use coollab_scenes::SceneLibrary;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{FunctionSlot, Interface, SlotId};
use utils::{OptionExt, Result, ResultExt, internal_error};

/// Pick the scene a node calls for one of its function slots, from the
/// library or among the project's scenes: one whose inputs and outputs fit
/// the slot. The node recompiles.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickScene {
    pub node: NodeId,
    /// The function slot's id, as its scene declares it.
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
        let Some(slot) = node
            .payload
            .function_slots()
            .find(|slot| slot.id.as_str() == self.slot)
        else {
            return Availability::Unavailable {
                reason: format!(
                    "node {} has no function slot \"{}\" to pick a scene for",
                    self.node, self.slot
                ),
            };
        };
        let Some(interface) = self.scene.interface(ctx) else {
            return self.scene.require(ctx);
        };
        match slot
            .constraint
            .verify_fit(interface, node.payload.bound_types())
            .with_context(|| format!("{} does not fit \"{}\"", self.scene.name(), self.slot))
            .fix("pick one of the scenes its dropdown lists")
        {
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
/// each by its name, sorted by it: what the nodes menu offers for the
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
    let Some(into) = document.scene_of(id) else {
        return Vec::new();
    };
    let fits = |interface: &Interface| {
        slot.constraint
            .verify_fit(interface, node.payload.bound_types())
            .is_ok()
    };
    let mut fitting: Vec<(String, SceneToRun)> = placeable::entries(document, library, into)
        .into_iter()
        .filter(|entry| entry.placeable_here.is_ok())
        .filter(|entry| entry.interface.as_deref().is_some_and(fits))
        .filter_map(|entry| match entry.placing {
            Placing::Scene(scene) => Some((entry.name, scene)),
            Placing::InputOutput(_) => None,
        })
        .collect();
    fitting.sort_by(|(a, _), (b, _)| a.cmp(b));
    fitting
}
