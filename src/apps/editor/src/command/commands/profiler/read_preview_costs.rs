use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use runtime::operations::AuthoredId;
use runtime::{OpStatistics, PullKind};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::HashMap;
use utils::Result;

/// What the preview costs: each node's typical and slow time over the last
/// frames counted, its scene's ops summed in, and each op of its last frame
/// with its recent CPU and GPU times, in milliseconds.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadPreviewCosts;

impl Command for ReadPreviewCosts {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let profile = ctx.preview_profile;
        let profiler = profile.profiler();
        let nodes: HashMap<AuthoredId, (NodeId, String)> = ctx
            .document
            .nodes()
            .map(|(id, node)| {
                (
                    id.authored_id(),
                    (id, node.payload.name(ctx.document.callable_scenes())),
                )
            })
            .collect();
        let node_costs: Vec<serde_json::Value> = nodes
            .iter()
            .filter_map(|(authored, (id, name))| {
                let timing = profile.node_timing(*authored)?;
                Some(serde_json::json!({ "node": id, "name": name, "timing": timing }))
            })
            .collect();
        let ops: Vec<serde_json::Value> = [PullKind::Step, PullKind::Render]
            .into_iter()
            .filter_map(|pull| Some((pull, profiler.latest(pull)?)))
            .flat_map(|(pull, frame)| frame.samples.iter().map(move |sample| (pull, sample)))
            .map(|(pull, sample)| {
                let node = sample.placed_by.and_then(|node| nodes.get(&node));
                serde_json::json!({
                    "pull": <&str>::from(pull),
                    "kind": <&str>::from(sample.kind),
                    "outcome": <&str>::from(sample.outcome),
                    "node": node.map(|(id, _)| id),
                    "name": node.map(|(_, name)| name),
                    "cpu_in_milliseconds": statistics_json(profiler.cpu_statistics(&sample.id)),
                    "gpu_in_milliseconds": statistics_json(profiler.gpu_statistics(&sample.id)),
                })
            })
            .collect();
        Ok(CommandOutput::Json(serde_json::json!({ "nodes": node_costs, "ops": ops })).into())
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

fn statistics_json(of_op: Option<OpStatistics>) -> Option<serde_json::Value> {
    let milliseconds = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
    of_op.map(|statistics| {
        serde_json::json!({
            "median": milliseconds(statistics.median),
            "p95": milliseconds(statistics.p95),
            "max": milliseconds(statistics.max),
        })
    })
}
