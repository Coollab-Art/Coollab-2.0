use super::{available_when, switcher, switcher_of_clip};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, SceneId};
use runtime::operations::prelude::WhileHidden;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set what a clip does while its layer shows another - pause, restart, let its time or its whole
/// scene run on - or what every clip of a Switcher setting none does.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetWhileHidden {
    pub of: WhileHiddenOf,
}

/// Whose behaviour while hidden is set.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WhileHiddenOf {
    /// One clip's: `None` follows its Switcher's default.
    Clip {
        clip: NodeId,
        #[serde(default)]
        while_hidden: Option<WhileHidden>,
    },
    /// The default of the Switcher `scene`.
    Switcher {
        scene: SceneId,
        while_hidden: WhileHidden,
    },
}

impl Command for SetWhileHidden {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_target(ctx, self.of)?;
        ctx.apply(match self.of {
            WhileHiddenOf::Clip { clip, while_hidden } => Edit::SetClipWhileHidden {
                id: clip,
                while_hidden,
            },
            WhileHiddenOf::Switcher {
                scene,
                while_hidden,
            } => Edit::SetWhileHidden {
                scene,
                while_hidden,
            },
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(verify_target(ctx, self.of))
    }

    fn display_name(&self) -> String {
        match self.of {
            WhileHiddenOf::Clip {
                while_hidden: Some(while_hidden),
                ..
            }
            | WhileHiddenOf::Switcher { while_hidden, .. } => {
                format!("While hidden: {}", while_hidden.label())
            }
            WhileHiddenOf::Clip {
                while_hidden: None, ..
            } => "While hidden: as the Switcher".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetWhileHidden {
    const RISK: Risk = Risk::Undoable;
}

fn verify_target(ctx: &CommandContext, of: WhileHiddenOf) -> Result<()> {
    match of {
        WhileHiddenOf::Clip { clip, .. } => switcher_of_clip(ctx, clip).map(|_| ()),
        WhileHiddenOf::Switcher { scene, .. } => switcher(ctx, scene).map(|_| ()),
    }
}
