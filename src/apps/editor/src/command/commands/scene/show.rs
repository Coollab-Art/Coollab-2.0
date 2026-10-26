use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Show a scene in the Nodes tab. Each scene keeps its own view: pan, zoom
/// and selection are where they were left.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Show {
    pub scene: SceneId,
}

impl Command for Show {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.node_graph.show_scene(self.scene);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_scene(ctx, self.scene)
    }

    fn display_name(&self) -> String {
        "Show the scene".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Show {
    const RISK: Risk = Risk::NonDestructive;
}
