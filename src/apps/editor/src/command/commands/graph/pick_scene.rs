use crate::command::commands::{Placing, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, Edit, NodeId, Origin, UiNodeKind};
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
    pub scene: Placing,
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
        let UiNodeKind::Scene(node) = &mut kind else {
            return Err(internal_error!(
                "picking a scene for node {}, which places no scene",
                self.node
            ));
        };
        node.picks.insert(slot, scene);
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
        if let Placing::Graph(name) = &self.scene {
            return Availability::Unavailable {
                reason: format!("{name} is a node of a graph's own, not a scene"),
            };
        }
        let Some(interface) = self.scene.interface(ctx) else {
            return self.scene.require(ctx);
        };
        match slot
            .constraint
            .verify_fit(&interface, node.payload.bound_types())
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
/// each by its name: the project's own that fit it - its graphs but those
/// placing the UiNode's own, and what it holds of other formats - sorted by
/// name, then the library's entries that fit it and that the project holds
/// no copy of, in the library's order. Fit at the types the UiNode is bound
/// to now: a Table not wired yet lets any scene reading single values in.
pub fn scenes_fitting(
    document: &Document,
    library: &SceneLibrary,
    id: NodeId,
    slot: &FunctionSlot,
) -> Vec<(String, Placing)> {
    let Some(node) = document.node(id) else {
        return Vec::new();
    };
    let fits = |interface: &Interface| {
        slot.constraint
            .verify_fit(interface, node.payload.bound_types())
            .is_ok()
    };
    let graphs = document
        .scene_of(id)
        .map(|scene| document.graphs_placeable_in(scene))
        .unwrap_or_default();
    let mut in_project: Vec<(String, Placing)> = document
        .called_scenes()
        .chain(graphs)
        .filter(|(id, _)| document.interface(*id).is_some_and(fits))
        .map(|(id, scene)| (scene.name().to_owned(), Placing::Scene(id)))
        .collect();
    in_project.sort_by(|(a, _), (b, _)| a.cmp(b));
    let in_library = library
        .entries()
        .filter(|entry| fits(entry.interface().as_ref()))
        .filter(|entry| {
            let origin = Origin::Library {
                entry: entry.id.clone(),
                version_hash: entry.version_hash(),
            };
            document.existing_copy(&origin).is_none()
        })
        .map(|entry| (entry.id.name.clone(), Placing::Library(entry.id.clone())));
    in_project.into_iter().chain(in_library).collect()
}
