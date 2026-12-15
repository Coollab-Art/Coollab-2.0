use super::{available_node, edit_kind};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, UiNodeKind};
use coollab_formats::{PlacedAs, PlacedScene, StoredKind};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Make a node placing a particle scene run it as a scene of its own, its
/// image an Image Generator's, or join it to the system of the particle scene
/// holding it as a pack, like a rule. Its wires and values stay where their
/// pins are still there.
#[derive(Deserialize, JsonSchema, Clone, Hash)]
#[serde(deny_unknown_fields)]
pub struct SetPlacedAs {
    pub node: NodeId,
    #[schemars(with = "crate::command::schema::PlacedAs")]
    pub placed_as: PlacedAs,
}

impl Command for SetPlacedAs {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let placed_as = self.placed_as;
        edit_kind(ctx, self.node, "placing a particle scene", |kind| {
            if kind.scene().is_none() || placed_as == PlacedAs::Rule {
                return Err(internal_error!(
                    "node {} places no scene to place as a scene or a pack",
                    self.node
                ));
            }
            let UiNodeKind::Placement {
                placed_as: placed, ..
            } = kind
            else {
                return Err(internal_error!("node {} places no scene", self.node));
            };
            *placed = placed_as;
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    /// Unavailable on a node placing no scene, or where the scene holding it
    /// may not hold it so: a pack outside a particle scene of its dimension.
    fn availability(&self, ctx: &CommandContext) -> Availability {
        let (_, kind) = match available_node(ctx, Some(self.node)) {
            Ok(node) => node,
            Err(unavailable) => return unavailable,
        };
        let Some(scene) = kind.scene() else {
            return Availability::unavailable(format!("node {} places no scene", self.node));
        };
        if self.placed_as == PlacedAs::Rule {
            return Availability::unavailable(
                "a scene is placed as a particle rule from the nodes menu, not switched to one",
            );
        }
        let placed = StoredKind::Scene(PlacedScene {
            scene,
            placed_as: self.placed_as,
        })
        .unplaced();
        match (ctx.document.scene_of(self.node))
            .map(|scene| ctx.document.verify_may_hold(scene, &placed))
        {
            Some(Ok(())) => Availability::Available,
            Some(Err(error)) => Availability::from(&error),
            None => Availability::unavailable(format!("node {} is in no scene", self.node)),
        }
    }

    fn display_name(&self) -> String {
        format!(
            "Place the particle scene as: {}",
            placed_as_label(self.placed_as)
        )
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// What the user reads `placed_as` as, the Inspector's choice and the
/// command's name alike.
pub fn placed_as_label(placed_as: PlacedAs) -> &'static str {
    match placed_as {
        PlacedAs::Scene => "Image",
        PlacedAs::Pack => "Pack",
        PlacedAs::Rule => "Rule",
    }
}

impl StaticRisk for SetPlacedAs {
    const RISK: Risk = Risk::Undoable;
}
