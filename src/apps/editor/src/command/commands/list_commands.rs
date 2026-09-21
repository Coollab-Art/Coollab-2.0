use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput, registry};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// Every command, with its id, its description and the JSON Schema of its
/// arguments. How a script or an agent discovers what it can ask for - read
/// this instead of guessing names.
#[derive(Deserialize, JsonSchema)]
pub struct ListCommands;

impl Command for ListCommands {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandOutput> {
        let commands: Vec<serde_json::Value> = registry::REGISTRY
            .iter()
            .map(|info| {
                let schema = (info.schema)().to_value();
                json!({
                    "id": info.id,
                    "description": schema.get("description").cloned().unwrap_or_default(),
                    "schema": schema,
                })
            })
            .collect();
        Ok(CommandOutput::Json(json!({ "commands": commands })))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List every command".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}
