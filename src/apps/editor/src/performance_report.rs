//! A performance report the user records, and sends with a bug report.

use crate::command::CommandOutput;
use crate::editor_state::EditorState;
use crate::feedback::{gzip, version};
use crate::logging::{log_timestamp_now, redact_home, system_info};
use profiler::{Recording, ScopeRecorder, ScopeReport, Trace};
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
/// The most a bundle may weigh compressed, its trace dropped past it: what
/// the endpoint's 5 MB leave beside the log (`MAX_COMPRESSED_LOG_BYTES`),
/// whose budget shrinks by what the bundle takes.
pub const MAX_COMPRESSED_BUNDLE_BYTES: usize = 512 * 1024;

/// A performance report being recorded: every scope, kept with its trace
/// (`239-Performance Report.md`).
pub struct PerformanceRecording {
    recording: Recording,
    /// On the editor's clock, which a test moves.
    started: Instant,
    /// The same moment in the log's time format: what lines the trace's
    /// times, counted from it, up with the log's lines.
    started_at_log_timestamp: String,
}

impl PerformanceRecording {
    pub fn start(recorder: &ScopeRecorder, now: Instant) -> Self {
        Self {
            recording: recorder.start(Trace::Keep),
            started: now,
            started_at_log_timestamp: log_timestamp_now(),
        }
    }

    pub fn has_reached_longest_recording(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= LONGEST_RECORDING
    }

    /// Rounded up: the last second shows 1, not 0.
    pub fn seconds_left(&self, now: Instant) -> u64 {
        LONGEST_RECORDING
            .saturating_sub(now.saturating_duration_since(self.started))
            .as_secs_f64()
            .ceil() as u64
    }

    pub fn time_left(&self, now: Instant) -> Duration {
        LONGEST_RECORDING.saturating_sub(now.saturating_duration_since(self.started))
    }
}

/// A finished report, as the JSON it is sent as, the user's home folder
/// redacted as the log's is.
#[derive(Debug)]
pub struct PerformanceBundle {
    /// In the log's time format.
    pub recording_started_at: String,
    pub json: String,
    /// `json` gzipped, as the endpoint gets it.
    pub gzipped: Vec<u8>,
}

impl PerformanceBundle {
    /// Ends `recording`, its trace dropped when the bundle would not fit
    /// [`MAX_COMPRESSED_BUNDLE_BYTES`] with it: the statistics say what is
    /// slow, the trace only shows it in time.
    fn from_recording(
        recording: PerformanceRecording,
        editor_measures: serde_json::Value,
    ) -> Result<Self> {
        let PerformanceRecording {
            recording,
            started_at_log_timestamp,
            ..
        } = recording;
        let scopes = recording.finish();
        let trace: Option<serde_json::Value> = scopes
            .chrome_trace()
            .map(|trace| serde_json::from_str(&trace))
            .transpose()
            .internal_context("the recording's trace is not JSON")?;
        let parts = BundleParts {
            recording_started_at: &started_at_log_timestamp,
            editor_measures: &editor_measures,
            scopes: &scopes,
        };
        let mut json = parts.json(trace.as_ref())?;
        let mut gzipped = gzip(&json).context("compressing the performance report")?;
        if trace.is_some() && gzipped.len() > MAX_COMPRESSED_BUNDLE_BYTES {
            json = parts.json(None)?;
            gzipped = gzip(&json).context("compressing the performance report")?;
        }
        Ok(Self {
            recording_started_at: started_at_log_timestamp,
            json,
            gzipped,
        })
    }
}

struct BundleParts<'a> {
    recording_started_at: &'a str,
    editor_measures: &'a serde_json::Value,
    scopes: &'a ScopeReport,
}

impl BundleParts<'_> {
    fn json(&self, trace: Option<&serde_json::Value>) -> Result<String> {
        let json = serde_json::to_string(&serde_json::json!({
            "version": version(),
            "recording_started_at": self.recording_started_at,
            "times": "the trace's in microseconds from `recording_started_at`, the rest in milliseconds",
            "system": system_info(),
            "editor": self.editor_measures,
            "scopes": self.scopes,
            "trace": trace,
        }))
        .internal_context("the performance report does not serialize")?;
        Ok(redact_home(&json))
    }
}

/// Finishes a recording off the UI thread, with what the editor measured
/// as it stopped, then offers it in the feedback dialog.
#[derive(derivative::Derivative)]
#[derivative(Debug)]
pub struct BundlePerformanceReport {
    #[derivative(Debug = "ignore")]
    pub recording: PerformanceRecording,
    /// Taken on the UI thread as it stopped.
    pub editor_measures: serde_json::Value,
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
        let bundle = Arc::new(PerformanceBundle::from_recording(
            self.recording,
            self.editor_measures,
        )?);
        let bytes = bundle.json.len();
        task.main(move |editor: &mut EditorState| editor.offer_performance_bundle(bundle))
            .await?;
        Ok(CommandOutput::Json(serde_json::json!({ "bytes": bytes })))
    }
}
