use crate::command::commands::history;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use crate::toasts::{Lifetime, Link, LinkTarget};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Delete a scene and everything in it. Undo brings it back whole, which the
/// notice it shows offers. The last one too: a project may hold no scene.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    pub scene: SceneId,
}

impl Command for Delete {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let name = (ctx.document.scene(self.scene))
            .map(|scene| scene.name().to_owned())
            .internal_context("deleting a scene that is gone, which availability refuses")?;
        ctx.apply(Edit::RemoveScene(self.scene))?;
        // A scene's work is lost by a misclick: the way back is offered
        // where the user looks (report `2026-12-09-94486b81`).
        ctx.toasts.notice_with(
            format!("Deleted {name}"),
            vec![Link {
                label: "Undo",
                target: LinkTarget::command(history::UndoIfLast {
                    entry: ctx.last_history_entry(),
                }),
            }],
            Lifetime::UntilClosed,
        );
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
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
