use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use compiler::particles::ParticleShape;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::EnumValueBridge;
use utils::Result;

/// The shape the particles of a particle scene have for its physics - a disk
/// or a box - which its renderers draw by default.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParticleShape {
    pub scene: SceneId,
    #[schemars(with = "crate::command::schema::ParticleShape")]
    pub shape: ParticleShape,
}

impl Command for SetParticleShape {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetParticleShape {
            scene: self.scene,
            shape: self.shape,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.document.scene(self.scene) {
            None => super::require_scene(ctx, self.scene),
            Some(scene) if scene.dimension().is_none() => Availability::Unavailable {
                reason: format!(
                    "scene {} is no particle scene: only a particle scene's particles have a shape",
                    self.scene
                ),
            },
            Some(_) => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        format!(
            "Shape the particles as a {}",
            self.shape.label().to_lowercase()
        )
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetParticleShape {
    const RISK: Risk = Risk::Undoable;
}
