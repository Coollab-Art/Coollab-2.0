use super::{available_node, edit_kind};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, UiNodeKind};
use coollab_formats::PlacedAs;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Make a node placing a particle scene run it as a scene of its own, its
/// image an Image Generator's, or join it to the system of the particle scene
/// holding it as a pack, like a rule. Its wires and values stay where their
/// pins are still there.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetPlacedAs {
    pub node: NodeId,
    #[schemars(with = "crate::command::schema::PlacedAs")]
    pub placed_as: PlacedAs,
}

impl SetPlacedAs {
    /// The node's kind once placed as asked; why it can't be otherwise.
    fn placed_kind(&self, ctx: &CommandContext) -> std::result::Result<UiNodeKind, Availability> {
        let (_, kind) = available_node(ctx, Some(self.node))?;
        let UiNodeKind::Scene(call) = kind else {
            return Err(Availability::Unavailable {
                reason: format!("node {} places no scene", self.node),
            });
        };
        let mut call = call.clone();
        call.placed_as = self.placed_as;
        let placed = UiNodeKind::Scene(call);
        let scene = ctx.document.scene_of(self.node);
        match scene.map(|scene| ctx.document.verify_may_hold(scene, &placed)) {
            Some(Ok(())) => Ok(placed),
            Some(Err(error)) => Err(Availability::from(&error)),
            None => Err(Availability::Unavailable {
                reason: format!("node {} is in no scene", self.node),
            }),
        }
    }
}

impl Command for SetPlacedAs {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let placed_as = self.placed_as;
        edit_kind(ctx, self.node, "placing a particle scene", |kind| {
            let UiNodeKind::Scene(call) = kind else {
                return Err(internal_error!("node {} places no scene", self.node));
            };
            call.placed_as = placed_as;
            Ok(())
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.placed_kind(ctx) {
            Ok(_) => Availability::Available,
            Err(unavailable) => unavailable,
        }
    }

    fn display_name(&self) -> String {
        match self.placed_as {
            PlacedAs::Scene => "Run the particle scene on its own".to_owned(),
            PlacedAs::Pack => "Pack the particle scene".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetPlacedAs {
    const RISK: Risk = Risk::Undoable;
}
