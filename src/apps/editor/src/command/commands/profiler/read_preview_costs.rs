use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::Document;
use crate::preview_profile::PreviewProfile;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// What the preview costs: each node's times over the last frames counted,
/// its scene's ops summed in, and each op of its last frame with its recent
/// CPU and GPU times.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadPreviewCosts;

impl Command for ReadPreviewCosts {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Ok(CommandOutput::Json(preview_costs_json(ctx.preview_profile, ctx.document)).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Read what each node and op of the preview costs".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadPreviewCosts {
    const RISK: Risk = Risk::ReadOnly;
}

/// Each node's times over the last frames counted, and each op of the last
/// frame with its recent times.
pub(in crate::command) fn preview_costs_json(
    profile: &PreviewProfile,
    document: &Document,
) -> serde_json::Value {
    let node_costs: Vec<serde_json::Value> = document
        .nodes()
        .filter_map(|(id, node)| {
            let timing = profile.node_timing(id.authored_id())?;
            let name = node.payload.name(document.callable_scenes());
            Some(serde_json::json!({ "node": id, "name": name, "timing": timing }))
        })
        .collect();
    let ops: Vec<serde_json::Value> = profile
        .last_frame_ops(document)
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "pull": <&str>::from(row.pull),
                "kind": <&str>::from(row.sample.kind),
                "outcome": <&str>::from(row.sample.outcome),
                "node": row.node.as_ref().map(|(id, _)| id),
                "name": row.node.as_ref().map(|(_, name)| name),
                "cpu": row.cpu.map(|statistics| statistics.summary()),
                "gpu": row.gpu.map(|statistics| statistics.summary()),
            })
        })
        .collect();
    serde_json::json!({ "nodes": node_costs, "ops": ops })
}
