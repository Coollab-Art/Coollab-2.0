use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use ::runtime::Counter;
use schemars::JsonSchema;
use serde::Deserialize;
use strum::IntoEnumIterator;
use utils::Result;

/// What the preview's runtime counted since the editor launched, each counter
/// with the op kinds that did it: ops executed and cache hits, submits,
/// readbacks, uploads and their bytes, texture and buffer copies, in-place
/// writes, evictions. Read twice around a change to see what it cost.
#[derive(Deserialize, JsonSchema)]
pub struct ReadCounters;

impl Command for ReadCounters {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let counted = ctx.preview.counter_snapshot();
        let counters: serde_json::Map<String, serde_json::Value> = Counter::iter()
            .map(|counter| {
                let by_op_kind: serde_json::Map<String, serde_json::Value> = counted
                    .by_op_kind(counter)
                    .into_iter()
                    .map(|(kind, count)| (format!("{kind:?}"), count.into()))
                    .collect();
                (
                    format!("{counter:?}"),
                    serde_json::json!({ "total": counted.get(counter), "by_op_kind": by_op_kind }),
                )
            })
            .collect();
        Ok(CommandOutput::Json(counters.into()).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Read what the runtime counted since launch".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReadCounters {
    const RISK: Risk = Risk::ReadOnly;
}
