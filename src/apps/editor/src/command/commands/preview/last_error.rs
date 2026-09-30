use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// The error drawn over the preview, from the last compile or render, or
/// `null` when there is none. `is_internal` means a bug on our side rather
/// than something the graph can fix. A blank or stale preview looks the same
/// as a graph that renders black until this is asked, since the error is
/// never logged.
#[derive(Deserialize, JsonSchema)]
pub struct LastError;

impl Command for LastError {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(match &ctx.last_error {
            Some(error) => CommandOutput::Json(json!({
                "message": error.message,
                "is_internal": error.is_internal,
            })),
            None => CommandOutput::Nothing,
        }
        .into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Show the preview's error".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for LastError {
    const MUTATES: Mutates = Mutates::Nothing;
}
