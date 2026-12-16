use super::{LAYER_PLACES, order_at_place, switcher_of_layer};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Edit;
use coollab_formats::LayerId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move a layer of a Switcher to another place in its stack: given an order between those of its
/// new neighbours, so a teammate moving another layer meanwhile keeps theirs.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveLayer {
    pub layer: LayerId,
    /// Its place among the layers once moved, from 0, the bottom.
    pub to: usize,
}

impl Command for MoveLayer {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let order = order_moved(ctx, self.layer, self.to)?;
        ctx.apply(Edit::SetLayerOrder {
            id: self.layer,
            order,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        Availability::from(&order_moved(ctx, self.layer, self.to))
    }

    fn display_name(&self) -> String {
        "Move a layer".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MoveLayer {
    const RISK: Risk = Risk::Undoable;
}

/// The order putting `layer` at the place `to` among the layers of its Switcher, the others
/// keeping theirs.
fn order_moved(ctx: &CommandContext, layer: LayerId, to: usize) -> Result<f64> {
    let (_, switcher) = switcher_of_layer(ctx, layer)?;
    let others: Vec<f64> = (switcher.layer_orders().into_iter())
        .filter(|(id, _)| *id != layer)
        .map(|(_, order)| order)
        .collect();
    order_at_place(&others, to, &LAYER_PLACES)
}
