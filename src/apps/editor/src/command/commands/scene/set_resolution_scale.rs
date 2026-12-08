use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Render a whole authored scene at a fraction of its resolution: `scale` times the render size,
/// 1 for the full resolution, 0.5 for half (four times fewer pixels to compute), above 1 to
/// supersample. Each node's own resolution scale multiplies it; what the scene outputs is read at
/// full size, upscaled: the user's trade of the scene's image for speed.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetResolutionScale {
    pub scene: SceneId,
    /// Greater than 0.
    pub scale: f64,
}

impl Command for SetResolutionScale {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetSceneResolutionScale {
            scene: self.scene,
            scale: self.scale,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.scale.is_nan() || self.scale <= 0. {
            return Availability::unavailable(format!(
                "a resolution scale of {}: set one above 0",
                self.scale
            ));
        }
        match ctx.document.scene(self.scene) {
            None => super::require_scene(ctx, self.scene),
            Some(scene) if scene.graph_source().is_none() => Availability::unavailable(format!(
                "scene {} is not authored: only a node graph or a particle scene has a resolution scale",
                self.scene
            )),
            Some(_) => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Set the scene's resolution scale".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::SceneResolutionScale(self.scene),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetResolutionScale {
    const RISK: Risk = Risk::Undoable;
}
