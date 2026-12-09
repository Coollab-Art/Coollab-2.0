use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::command::commands::history;
use crate::document::{Edit, SceneId};
use crate::toasts::{Lifetime, Link, LinkTarget};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::Duration;
use utils::Result;

/// Delete a scene and everything in it. Undo brings it back whole, which the
/// notice it shows offers. The last
/// node graph or particle scene can't be deleted: there would be nowhere to
/// place a node.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    pub scene: SceneId,
}

impl Command for Delete {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let name = (ctx.document.scene(self.scene)).map(|scene| scene.name().to_owned());
        ctx.apply(Edit::RemoveScene(self.scene))?;
        // A scene's work is lost by a misclick: the way back is offered
        // where the user looks (report `2026-12-09-94486b81`).
        let undo_count = ctx.undo_count();
        ctx.toasts.notice_with(
            format!("Deleted {}", name.as_deref().unwrap_or("the scene")),
            vec![Link {
                label: "Undo",
                target: LinkTarget::Command(Box::new(move || {
                    Box::new(history::UndoLast { undo_count })
                })),
            }],
            Lifetime::Fades(Duration::from_secs(10)),
        );
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.scene_graph(self.scene).is_some() && ctx.document.authored_scene_count() < 2
        {
            return Availability::unavailable(
                "a project keeps at least one node graph or particle scene",
            );
        }
        super::require_scene(ctx, self.scene)
    }

    fn display_name(&self) -> String {
        "Delete the scene".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Delete {
    const RISK: Risk = Risk::Undoable;
}
