use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use runtime::PullKind;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// What the preview's last frame cost: each node's typical and slow time
/// over the last two seconds, its scene's ops summed in, and each op of the
/// frame with what became of it (executed, served from the cache, loading)
/// and the median, 95th percentile and max of its own CPU and GPU time, in
/// milliseconds. What the `runtime.module` window and the graph's
/// performance badges show.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadOpProfile;

impl Command for ReadOpProfile {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let profile = ctx.preview_profile;
        let profiler = profile.ops();
        let milliseconds = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
        let statistics = |statistics: Option<runtime::OpStatistics>| {
            statistics.map(|statistics| {
                serde_json::json!({
                    "median": milliseconds(statistics.median),
                    "p95": milliseconds(statistics.p95),
                    "max": milliseconds(statistics.max),
                })
            })
        };
        let nodes: Vec<serde_json::Value> = ctx
            .document
            .nodes()
            .filter_map(|(id, node)| {
                let timing = profile.node_timing(id.authored_id())?;
                Some(serde_json::json!({
                    "node": id,
                    "name": node.payload.name(ctx.document.callable_scenes()),
                    "timing": timing,
                }))
            })
            .collect();
        let ops: Vec<serde_json::Value> = [PullKind::Step, PullKind::Render]
            .into_iter()
            .filter_map(|pull| Some((pull, profiler.latest(pull)?)))
            .flat_map(|(pull, frame)| frame.samples.iter().map(move |sample| (pull, sample)))
            .map(|(pull, sample)| {
                serde_json::json!({
                    "pull": format!("{pull:?}"),
                    "kind": <&str>::from(sample.kind),
                    "outcome": format!("{:?}", sample.outcome),
                    "placed_by": sample.id.call_path.outermost_placed_by().map(|node| node.0),
                    "cpu": statistics(profiler.cpu_statistics(&sample.id)),
                    "gpu": statistics(profiler.gpu_statistics(&sample.id)),
                })
            })
            .collect();
        Ok(CommandOutput::Json(serde_json::json!({ "nodes": nodes, "ops": ops })).into())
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

impl StaticRisk for ReadOpProfile {
    const RISK: Risk = Risk::ReadOnly;
}
