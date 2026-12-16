use super::{COLUMN_PLACES, order_at_place, switcher, verify_column};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use coollab_formats::GridColumnId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move a column of a Switcher to another place, its clips with it: given an order between those
/// of its new neighbours, so a teammate moving another column meanwhile keeps theirs. A layer
/// selecting it keeps selecting it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveColumn {
    pub scene: SceneId,
    pub column: GridColumnId,
    /// Its place among the columns once moved, from 0, the leftmost.
    pub to: usize,
}

impl Command for MoveColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let order = order_moved(ctx, self.scene, self.column, self.to)?;
        ctx.apply(Edit::SetGridColumnOrder {
            scene: self.scene,
            id: self.column,
            order,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        Availability::from(&order_moved(ctx, self.scene, self.column, self.to))
    }

    fn display_name(&self) -> String {
        "Move a column".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MoveColumn {
    const RISK: Risk = Risk::Undoable;
}

/// The order putting `column` at the place `to` among the columns of the Switcher `scene`, the
/// others keeping theirs.
fn order_moved(
    ctx: &CommandContext,
    scene: SceneId,
    column: GridColumnId,
    to: usize,
) -> Result<f64> {
    let switcher = switcher(ctx, scene)?;
    verify_column(switcher, column)?;
    let others: Vec<f64> = (switcher.column_orders().into_iter())
        .filter(|(id, _)| *id != column)
        .map(|(_, order)| order)
        .collect();
    order_at_place(&others, to, &COLUMN_PLACES)
}
