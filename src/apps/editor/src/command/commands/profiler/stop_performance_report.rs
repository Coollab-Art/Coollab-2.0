use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::debug_options::options_on;
use crate::performance_report::BundlePerformanceReport;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Stops the performance report recording, bundles it with what the editor
/// measured - its frame times, the preview's costs, etc. - and opens the bug
/// report it can be sent with. Answers the bundle's size.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopPerformanceReport;

impl Command for StopPerformanceReport {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let recording = ctx
            .scope_recordings
            .performance_recording
            .take()
            .internal_context("no performance report recording, which availability refuses")?;
        let editor_measures = serde_json::json!({
            "frame_times": ctx.frame_times.summary(web_time::Instant::now()),
            "tasks": ctx.tasks.statistics(),
            "preview_costs": ctx.preview_profile.costs_json(ctx.document),
            "counters": ctx.preview.counter_snapshot(),
            "resources": ctx.resource_monitor.latest(),
            "debug_options_on": options_on(),
        });
        let handle = ctx.tasks.spawn(BundlePerformanceReport {
            recording,
            editor_measures,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.scope_recordings.performance_recording {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "no performance report is recording: start one with `profiler.start_performance_report`".to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        "Stop the performance report".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StopPerformanceReport {
    const RISK: Risk = Risk::NonDestructive;
}
