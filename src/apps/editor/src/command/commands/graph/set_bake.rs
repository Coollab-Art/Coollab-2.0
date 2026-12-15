use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, AuthoredId};
use compiler::BakeSetting;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set whether the nodes reading a node's output read it baked - computed once per pixel into an
/// image, then read from it - or compute it at each read. `Auto` bakes where it estimates a bake
/// cheaper and losing no detail; `Always` may trade detail for speed; `Never` may only cost speed.
/// A node that can only read an image bakes it whatever this says.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBake {
    pub node: AuthoredId,
    #[schemars(with = "crate::command::schema::BakeSetting")]
    pub bake: BakeSetting,
}

impl Command for SetBake {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetBake {
            id: self.node,
            bake: self.bake,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_scene_node(ctx, self.node)
    }

    fn display_name(&self) -> String {
        format!("Set the node's bake switch to {}", self.bake)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetBake {
    const RISK: Risk = Risk::Undoable;
}
