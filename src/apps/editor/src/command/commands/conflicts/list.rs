use super::unsettled;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::conflicts_window::{describe, describe_cell, describe_orphan};
use crate::document::Conflict;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// What this session and others changed at once, not settled yet: each with
/// its id, what it is, who else changed it, both values and which one the
/// project kept; for a cell of a Switcher both filled, the clip it shows and
/// the one it hides; for a clip left in no cell, that clip.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct List;

impl Command for List {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let conflicts: Vec<serde_json::Value> = unsettled(ctx)
            .into_iter()
            .flatten()
            .map(|(id, conflict)| match conflict {
                Conflict::Field(conflict) => json!({
                    "id": id,
                    "what": describe(ctx.document, &conflict.field),
                    "other": conflict.other,
                    "mine": conflict.mine,
                    "theirs": conflict.theirs,
                    "kept": if conflict.kept_mine { "mine" } else { "theirs" },
                }),
                Conflict::Cell(conflict) => json!({
                    "id": id,
                    "what": describe_cell(ctx.document, conflict),
                    "other": conflict.other,
                    "shown": conflict.shown,
                    "hidden": conflict.hidden,
                }),
                Conflict::Orphan(conflict) => json!({
                    "id": id,
                    "what": describe_orphan(ctx.document, conflict),
                    "other": conflict.other,
                    "clip": conflict.clip,
                }),
            })
            .collect();
        Ok(CommandOutput::Json(json!(conflicts)).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List what you and others changed at once".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for List {
    const RISK: Risk = Risk::ReadOnly;
}
