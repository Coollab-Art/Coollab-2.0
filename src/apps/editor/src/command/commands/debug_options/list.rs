use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk, registry,
};
use crate::debug_options::all_options;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::{DebugOptionKind, Result};

/// The debug tools the editor has: every debug option, with whether it is
/// on and what it does, and the commands the Debug menu shows as buttons.
/// Read this when something needs debugging, before adding logs by hand.
/// Set an option with `debug_options.set`.
#[derive(Deserialize, JsonSchema)]
pub struct List;

impl Command for List {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let options: Vec<serde_json::Value> = all_options()
            .map(|option| {
                json!({
                    "id": option.id,
                    "kind": match option.kind {
                        DebugOptionKind::Toggle => "toggle",
                        DebugOptionKind::Window => "window",
                        DebugOptionKind::Choice(_) => "choice",
                    },
                    "on": option.is_on(),
                    "choice": option.choice(),
                    "choices": match option.kind {
                        DebugOptionKind::Choice(choices) => choices,
                        DebugOptionKind::Toggle | DebugOptionKind::Window => &[][..],
                    },
                    "description": option.description(),
                })
            })
            .collect();
        let buttons: Vec<&str> = registry::REGISTRY
            .iter()
            .filter(|info| info.is_debug_button)
            .map(|info| info.id)
            .collect();
        Ok(CommandOutput::Json(json!({ "options": options, "buttons": buttons })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List the debug options".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for List {
    const RISK: Risk = Risk::ReadOnly;
}
