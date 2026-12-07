use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::errors::Report;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use utils::Result;

/// What is wrong right now (`active`: the compile error over the preview, a
/// library file that does not parse, ...) and everything reported this session
/// (`history`, oldest first, with `cleared` on a condition since fixed).
/// Each error says its `kind` - `user` can be fixed by the user, `internal`
/// is a bug on our side, `unsupported` a feature we lack - its `fixes`, and
/// the `nodes` it points at when it knows - a node hidden inside another (a
/// function picked for its input) itself, not the one showing it, which
/// `canvas.select` and `canvas.focus` show it as. A blank or stale preview is
/// otherwise indistinguishable from a graph that renders black.
#[derive(Deserialize, JsonSchema)]
pub struct List;

impl Command for List {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let active: Vec<_> = ctx
            .errors
            .statuses()
            .map(|(key, report)| {
                let mut value = describe(report);
                value["status"] = json!(format!("{key:?}"));
                value
            })
            .collect();
        let history: Vec<_> = ctx
            .errors
            .history()
            .map(|entry| {
                let mut value = describe(&entry.report);
                if let Some((key, cleared)) = &entry.status {
                    value["status"] = json!(format!("{key:?}"));
                    value["cleared"] = json!(cleared);
                }
                value
            })
            .collect();
        Ok(CommandOutput::Json(json!({ "active": active, "history": history })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "List the errors".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for List {
    const RISK: Risk = Risk::ReadOnly;
}

fn describe(report: &Report) -> serde_json::Value {
    json!({
        "headline": report.error.headline(),
        "details": report.error.details(),
        "kind": report.error.kind(),
        "fixes": report.error.fixes(),
        "nodes": report.nodes(),
    })
}
