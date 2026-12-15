use super::{available_when, switcher};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use coollab_formats::GridColumnId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add a column on the right of a Switcher's others, its cells empty. Answers with its id. A
/// teammate adding one at once adds their own beside it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddColumn {
    pub scene: SceneId,
    /// What its layers' selections show it as; none shows its number.
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for AddColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let order = switcher(ctx, self.scene)?.order_after_last_column();
        let id: GridColumnId = ctx.node_ids.mint();
        ctx.apply(Edit::AddGridColumn {
            scene: self.scene,
            id,
            name: self.name,
            order,
        })?;
        Ok(CommandOutput::Json(serde_json::json!({ "column": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(switcher(ctx, self.scene).map(|_| ()))
    }

    fn display_name(&self) -> String {
        "Add a column".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddColumn {
    const RISK: Risk = Risk::Undoable;
}
