//! The editor's recordings of timing scopes (`guidelines/profiling.md`): the
//! `profiler.scope_timings` window's, while it is open, the one the
//! `profiler.*` commands start and stop, and a performance report's. Each is
//! a recording of its own, so none ends another's.

use crate::performance_report::PerformanceRecording;
use profiler::{FlightRecording, Recording, ScopeRecorder, ScopeReport, Trace};
use std::time::Duration;
use web_time::Instant;

/// How far back the UI thread's flight recording keeps its scopes: past a freeze's longest
/// frame and the seconds its judgment may wait.
const FLIGHT_KEEPS_FOR: Duration = Duration::from_secs(10);

pub struct ScopeRecordings {
    pub recorder: ScopeRecorder,
    /// The UI thread's last scopes, always: what a frozen frame ran, which its report logs.
    pub flight: FlightRecording,
    /// The `profiler.*` commands', between `profiler.start_recording` and
    /// its stop.
    pub command_recording: Option<Recording>,
    /// A performance report's, between its start and its stop.
    pub performance_recording: Option<PerformanceRecording>,
    window: Option<WindowRecording>,
}

/// The window's recording, and what it measured when last read.
struct WindowRecording {
    recording: Recording,
    report: ScopeReport,
    read_at: Instant,
}

impl ScopeRecordings {
    /// Called on the UI thread, which its flight recording records.
    pub fn new(recorder: ScopeRecorder) -> Self {
        Self {
            flight: recorder.start_flight(FLIGHT_KEEPS_FOR),
            recorder,
            command_recording: None,
            performance_recording: None,
            window: None,
        }
    }

    /// What the window's recording measured, read again twice a second: a
    /// report merges every thread's statistics, too much for every frame.
    /// The recording starts when the window opens and ends when it closes:
    /// called every frame, open or not.
    pub fn window_report(&mut self, is_window_open: bool) -> Option<&ScopeReport> {
        if !is_window_open {
            self.window = None;
            return None;
        }
        let window = self.window.get_or_insert_with(|| {
            let recording = self.recorder.start(Trace::Skip);
            WindowRecording {
                report: recording.snapshot(),
                recording,
                read_at: Instant::now(),
            }
        });
        if window.read_at.elapsed() >= Duration::from_millis(500) {
            window.report = window.recording.snapshot();
            window.read_at = Instant::now();
        }
        Some(&window.report)
    }
}
