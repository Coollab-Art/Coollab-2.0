use super::{available_when, verify_free_cell};
use crate::command::commands::{Placing, SceneToRun, placed_kind, require_placeable_in};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, GridCell, NodeId, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Fill an empty cell of a Switcher with a clip placing a scene. Answers with the clip's id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FillCell {
    pub scene: SceneId,
    pub cell: GridCell,
    pub place: SceneToRun,
}

impl Command for FillCell {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_free_cell(ctx, self.scene, self.cell)?;
        let kind = placed_kind(ctx, &Placing::Scene(self.place.clone()), self.scene)?;
        let id: NodeId = ctx.node_ids.mint();
        ctx.apply(Edit::AddClip {
            id,
            scene: self.scene,
            cell: self.cell,
            kind,
        })?;
        Ok(CommandOutput::Json(serde_json::json!({ "clip": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(verify_free_cell(ctx, self.scene, self.cell)).and_then(|| {
            require_placeable_in(&Placing::Scene(self.place.clone()), ctx, self.scene)
        })
    }

    fn display_name(&self) -> String {
        format!("Fill a cell with {}", self.place.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for FillCell {
    const RISK: Risk = Risk::Undoable;
}
