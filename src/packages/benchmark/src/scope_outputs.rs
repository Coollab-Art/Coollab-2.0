use profiler::{Recording, ScopeRecorder, Trace};
use std::path::PathBuf;
use tracing_subscriber::layer::SubscriberExt;
use utils::{OptionExt, Result, ResultExt};

/// Where a run writes what its scopes measured: the tests app's run takes
/// these as flags, a bench resolves them from its `BenchOutputs`.
#[derive(clap::Args, Default)]
pub struct ScopeOutputs {
    /// Time every scope while the run goes (each executed op, task slice,
    /// compile phase), and write their statistics per scope and thread to
    /// FILE, as JSON (`guidelines/profiling.md`)
    #[arg(long, value_name = "FILE")]
    pub scope_timings_out: Option<PathBuf>,

    /// Write a trace of every scope to FILE, in the Chrome trace format that
    /// ui.perfetto.dev opens
    #[arg(long, value_name = "FILE")]
    pub trace_out: Option<PathBuf>,
}

impl ScopeOutputs {
    /// A recording of every scope from now on, when either flag asks for
    /// one, its recorder installed as the global subscriber: a run installs
    /// no other.
    pub fn start_recording(&self) -> Result<Option<Recording>> {
        if self.scope_timings_out.is_none() && self.trace_out.is_none() {
            return Ok(None);
        }
        let recorder = ScopeRecorder::new();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(recorder.layer()),
        )
        .internal_context("no subscriber is installed before the scope recorder")?;
        Ok(Some(
            recorder.start(Trace::keep_if(self.trace_out.is_some())),
        ))
    }

    /// `run`, its scopes recorded and written where the flags say, when they
    /// ask for any.
    pub fn record<T>(&self, run: impl FnOnce() -> Result<T>) -> Result<T> {
        let recording = self.start_recording()?;
        let ran = run()?;
        if let Some(recording) = recording {
            self.write(recording)?;
        }
        Ok(ran)
    }

    /// Writes what `recording` measured where the flags say.
    #[expect(clippy::print_stdout, reason = "a run's report, to its terminal")]
    pub fn write(&self, recording: Recording) -> Result<()> {
        let report = recording.finish();
        if let Some(path) = &self.scope_timings_out {
            let json = serde_json::to_string_pretty(&report)
                .internal_context("a scope report serializes")?;
            utils::write_atomically(path, json.as_bytes())?;
            println!("Scope timings written to {}", path.display());
        }
        if let Some(path) = &self.trace_out {
            let trace = report
                .chrome_trace()
                .internal_context("the recording kept its trace")?;
            utils::write_atomically(path, trace.as_bytes())?;
            println!("Trace written to {}", path.display());
        }
        Ok(())
    }
}
