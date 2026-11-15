//! A performance report: the user records what is slow, and sends it with a
//! bug report. While it records, every timing scope is kept with its trace;
//! when it stops, the editor's always-on measures join it - its frames, its
//! tasks, the preview's costs, the runtime's counters and resources - into
//! one JSON, the user's home folder redacted like the log's
//! (`239-Performance Report.md`).

use crate::command::CommandOutput;
use crate::editor_state::EditorState;
use profiler::{Recording, ScopeRecorder, Trace};
use std::sync::Arc;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Result, ResultExt};
use web_time::Instant;

/// A recording stops by itself after this: enough to reproduce a slowness,
/// little enough to send.
pub const LONGEST_RECORDING: Duration = Duration::from_secs(30);
/// The most a report's compressed bundle may weigh, its trace dropped past
/// it: the endpoint takes 5 MB in all, the log takes up to 3 MB of it, and
/// base64 adds a third.
const BUNDLE_BYTES_SENT: usize = 768 * 1024;

/// A performance report being recorded.
pub struct PerformanceRecording {
    recording: Recording,
    started: Instant,
    /// When it started, in the log's own format: what lines up the trace's
    /// times, relative to it, with the log's lines.
    started_at: String,
}

impl PerformanceRecording {
    pub fn start(recorder: &ScopeRecorder) -> Self {
        Self {
            recording: recorder.start(Trace::Keep),
            started: Instant::now(),
            started_at: crate::logging::local_timestamp(),
        }
    }

    /// Whether it recorded as long as a recording may.
    pub fn is_due(&self) -> bool {
        self.started.elapsed() >= LONGEST_RECORDING
    }

    pub fn seconds_left(&self) -> u64 {
        LONGEST_RECORDING
            .saturating_sub(self.started.elapsed())
            .as_secs()
    }
}

/// A finished report, as the JSON it is sent as.
#[derive(Debug)]
pub struct PerformanceBundle {
    /// When its recording started, in the log's format.
    pub recorded_at: String,
    pub json: String,
}

/// Finishes a recording off the UI thread - its statistics, its trace - with
/// what the editor measured as it stopped, then offers it in the feedback
/// dialog.
#[derive(derivative::Derivative)]
#[derivative(Debug)]
pub struct BundlePerformanceReport {
    #[derivative(Debug = "ignore")]
    pub recording: PerformanceRecording,
    /// The editor's always-on measures, taken on the UI thread as it stopped.
    pub editor: serde_json::Value,
}

impl Task for BundlePerformanceReport {
    type Output = CommandOutput;

    fn name(&self) -> String {
        "Bundle the performance report".to_owned()
    }

    fn family(&self) -> Family {
        Family::Visible
    }

    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::ProgressBar
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let bundle = Arc::new(bundle(self.recording, self.editor)?);
        let bytes = bundle.json.len();
        task.main(move |editor: &mut EditorState| editor.offer_performance_report(bundle))
            .await?;
        Ok(CommandOutput::Json(serde_json::json!({ "bytes": bytes })))
    }
}

fn bundle(recording: PerformanceRecording, editor: serde_json::Value) -> Result<PerformanceBundle> {
    let PerformanceRecording {
        recording,
        started_at,
        ..
    } = recording;
    let scopes = recording.finish();
    let trace: Option<serde_json::Value> = scopes
        .chrome_trace()
        .map(|trace| serde_json::from_str(&trace))
        .transpose()
        .internal_context("the recording's trace is not JSON")?;
    let json_of = |trace: Option<&serde_json::Value>| -> Result<String> {
        let json = serde_json::to_string(&serde_json::json!({
            "version": crate::feedback::version(),
            "recorded_at": started_at,
            "times": "the trace's in microseconds from `recorded_at`, the rest in milliseconds",
            "editor": editor,
            "scopes": scopes,
            "trace": trace,
        }))
        .internal_context("the performance report does not serialize")?;
        Ok(crate::logging::redact_home(&json))
    };
    let mut json = json_of(trace.as_ref())?;
    if trace.is_some() && crate::feedback::gzip(&json)?.len() > BUNDLE_BYTES_SENT {
        // The statistics say what is slow; the trace only shows it in time.
        json = json_of(None)?;
    }
    Ok(PerformanceBundle {
        recorded_at: started_at,
        json,
    })
}
