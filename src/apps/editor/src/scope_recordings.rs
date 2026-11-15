//! The editor's recordings of timing scopes (`guidelines/profiling.md`): the
//! `profiler.scope_timings` window's, while it is open, and the one the
//! `profiler.*` commands start and stop. Each is a recording of its own, so
//! neither ends the other's.

use crate::performance_report::PerformanceRecording;
use profiler::{Recording, ScopeRecorder, ScopeReport, Trace};
use std::time::Duration;
use web_time::Instant;

pub struct ScopeRecordings {
    pub recorder: ScopeRecorder,
    /// The `profiler.*` commands', between `profiler.start_recording` and
    /// its stop.
    pub command_recording: Option<Recording>,
    /// A performance report's, between its start and its stop.
    pub performance_report: Option<PerformanceRecording>,
    window: Option<WindowRecording>,
}

/// The window's recording, and what it measured when last read.
struct WindowRecording {
    recording: Recording,
    report: ScopeReport,
    read_at: Instant,
}

impl ScopeRecordings {
    pub fn new(recorder: ScopeRecorder) -> Self {
        Self {
            recorder,
            command_recording: None,
            performance_report: None,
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
