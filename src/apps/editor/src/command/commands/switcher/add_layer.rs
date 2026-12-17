use super::switcher;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use coollab_formats::LayerId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, first_unused, order_after_last};

/// Add a layer on top of a Switcher's others, empty, its transition a Mix of Colors and its blend
/// Normal, nested in it once the library holds them (`coollab_formats::layer_function_inputs`),
/// each picked as a Blend node's (`graph.pick_implementation`). Answers with its id.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddLayer {
    pub scene: SceneId,
    /// "Layer 2" when none is given: the first number no layer of the Switcher is named after.
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for AddLayer {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (order, name) = {
            let switcher = switcher(ctx, self.scene)?;
            let top = order_after_last(switcher.layers().values().map(|layer| layer.order));
            let name = self.name.clone().unwrap_or_else(|| {
                first_unused(
                    |number| format!("Layer {number}"),
                    |name| switcher.layers().values().any(|layer| layer.name == name),
                )
            });
            (top, name)
        };
        let id: LayerId = ctx.node_ids.mint();
        ctx.apply(Edit::AddLayer {
            scene: self.scene,
            id,
            name,
            order,
        })?;
        Ok(CommandOutput::Json(serde_json::json!({ "layer": id })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        Availability::from(&switcher(ctx, self.scene))
    }

    fn display_name(&self) -> String {
        "Add a layer".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddLayer {
    const RISK: Risk = Risk::Undoable;
}
