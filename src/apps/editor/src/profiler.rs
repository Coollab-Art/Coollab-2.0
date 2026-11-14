//! The editor's recordings of timing scopes (`guidelines/profiling.md`): the
//! `profiler.scope_timings` window's, while it is open, and the one the
//! `profiler.*` commands start and stop. Each is a recording of its own, so
//! neither ends the other's.

use benchmark::{Recording, ScopeRecorder, Trace};

pub struct Profiler {
    /// `None` without a log: nothing records.
    pub recorder: Option<ScopeRecorder>,
    /// The `profiler.*` commands', between `profiler.start_recording` and
    /// its stop.
    pub command_recording: Option<Recording>,
    window_recording: Option<Recording>,
}

impl Profiler {
    pub fn new(recorder: Option<ScopeRecorder>) -> Self {
        Self {
            recorder,
            command_recording: None,
            window_recording: None,
        }
    }

    /// The window's recording, started when it opens and ended when it
    /// closes: called every frame, open or not.
    pub fn window_recording(&mut self, is_window_open: bool) -> Option<&Recording> {
        if !is_window_open {
            self.window_recording = None;
            return None;
        }
        if self.window_recording.is_none() {
            self.window_recording = self
                .recorder
                .as_ref()
                .map(|recorder| recorder.start(Trace::Skip));
        }
        self.window_recording.as_ref()
    }
}
