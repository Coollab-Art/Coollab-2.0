//! The editor's log: one file per session, with the same entries as the
//! console, a header saying what build runs on what machine, and a marker
//! that says whether the last session ended cleanly. The file is the one
//! record a bug report relies on, and what `log.read` reads for an agent.
//!
//! Each session holds an OS lock on its `<log>.running` marker and removes it
//! on a clean exit (`Logging::exit_cleanly`). The OS drops the lock with the
//! process, so a marker the next launch can lock was left by a crash, and one
//! it can't belongs to an editor still running, whose log is never pruned.
//!
//! Native only: a browser has no file to write, so there the console is all
//! there is.

mod command_log;
#[cfg(not(target_arch = "wasm32"))]
mod crash;
#[cfg(not(target_arch = "wasm32"))]
mod fatal;
#[cfg(not(target_arch = "wasm32"))]
mod files;
#[cfg(not(target_arch = "wasm32"))]
mod forward;
#[cfg(not(target_arch = "wasm32"))]
mod line_format;
#[cfg(not(target_arch = "wasm32"))]
mod redact;
#[cfg(not(target_arch = "wasm32"))]
mod stdio;
#[cfg(not(target_arch = "wasm32"))]
mod system_info;
mod tasks;
#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "`TestEditor` takes a part; the rest serves the unit tests"
    )
)]
#[expect(clippy::unwrap_used, reason = "test code, which may panic")]
pub mod test_support;

pub use command_log::CommandLog;
#[cfg(not(target_arch = "wasm32"))]
pub use crash::{answer_crash, install_panic_hook};
#[cfg(not(target_arch = "wasm32"))]
pub use fatal::install_fatal_handlers;
#[cfg(not(target_arch = "wasm32"))]
pub use files::parts_of;
#[cfg(not(target_arch = "wasm32"))]
pub use forward::LibraryEvents;
#[cfg(not(target_arch = "wasm32"))]
pub use line_format::entry_level;
#[cfg(not(target_arch = "wasm32"))]
pub use system_info::system_info;
pub use tasks::log_task_event;

use profiler::ScopeRecorder;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
#[cfg(not(target_arch = "wasm32"))]
use tracing::Metadata;
use tracing_subscriber::filter::EnvFilter;
#[cfg(not(target_arch = "wasm32"))]
use tracing_subscriber::filter::{FilterExt, FilterFn, filter_fn};
#[cfg(not(target_arch = "wasm32"))]
use tracing_subscriber::layer::SubscriberExt;
#[cfg(not(target_arch = "wasm32"))]
use tracing_subscriber::util::SubscriberInitExt;
#[cfg(not(target_arch = "wasm32"))]
use tracing_subscriber::{Layer, fmt};
use tracing_subscriber::{Registry, reload};
#[cfg(not(target_arch = "wasm32"))]
use utils::{Error, Result, ResultExt};

/// Where this session logs, for whoever reads the file back: `log.read`,
/// the bug report, the crash prompt.
#[derive(Clone, Debug)]
pub struct LogSession {
    /// The session's first part; a long session rolls into more
    /// (`files::parts_of`).
    pub file: PathBuf,
    /// The log of a session that ended without a clean exit, not yet
    /// reported or dismissed. Kept from pruning until it is.
    pub unanswered_crash: Option<PathBuf>,
}

/// The session, until the app exits ([`Logging::exit_cleanly`]). Dropping it
/// flushes and ends the writers.
#[cfg(not(target_arch = "wasm32"))]
pub struct Logging {
    /// What libraries log as warnings and errors, for the error sink.
    pub library_events: LibraryEvents,
    pub session: Option<LogSession>,
    /// What records the timing scopes, installed with the subscriber.
    pub scope_recorder: ScopeRecorder,
    /// Held while the session runs: what tells the next launch whether it
    /// crashed.
    marker: Option<utils::RunningLock>,
    /// What went wrong without stopping the log, for the editor to show
    /// once it can: an old log that could not be pruned.
    pub warnings: Vec<Error>,
}

/// The filter, kept to switch the verbose option on and off.
static FILTER: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();

/// Installs the global subscriber. `log_directory` is where this session's
/// file goes, along with what native libraries print (`stdio`); `None` logs
/// to the console only (a test, a browser).
///
/// The console, the file and the error sink share one filter, which passes
/// events only: a span is a timing scope (`guidelines/profiling.md`), never
/// part of a log line. The console writer is lossy - a slow terminal drops
/// lines rather than stalling a frame - and the file's is not.
#[cfg(not(target_arch = "wasm32"))]
pub fn init(log_directory: Option<&Path>) -> Result<Logging> {
    let (filter, handle) = reload::Layer::new(filter(false));
    let library_events = LibraryEvents::default();
    let mut guards = Vec::new();
    let mut capture_failure = None;
    let console = match log_directory.map(|_| stdio::capture()) {
        None => Console::Stdout,
        Some(Ok(captured)) => match captured.console {
            Some(file) => Console::Captured(file),
            None => Console::None,
        },
        Some(Err(error)) => {
            capture_failure = Some(
                error
                    .context("what native libraries print is not in this session's log")
                    .fix("nothing to do: the log still has everything else"),
            );
            Console::Stdout
        }
    };
    let stdout = console_layer(console, &mut guards);
    let (file, session, marker, mut warnings) = match log_directory {
        Some(directory) => {
            let (layer, session, marker, warnings) = file_layer(directory, &mut guards)?;
            (Some(layer), Some(session), marker, warnings)
        }
        None => (None, None, None, Vec::new()),
    };
    // `Layer::and_then`, not `Option::and_then`: both are optional layers.
    let log = Layer::and_then(stdout, file)
        .and_then(forward::ForwardLibraryEvents(library_events.clone()))
        .with_filter(filter.and(events_only()));
    let scope_recorder = ScopeRecorder::new();
    tracing_subscriber::registry()
        .with(log)
        .with(scope_recorder.layer())
        .try_init()
        .internal_context("a global tracing subscriber was already installed")?;
    warnings.extend(capture_failure);
    // Only the installed filter's handle: one kept from an init that failed
    // would switch a filter nothing reads.
    let _ = FILTER.set(handle);
    *utils::lock(&WRITERS) = Some(guards);
    Ok(Logging {
        library_events,
        session,
        scope_recorder,
        marker,
        warnings,
    })
}

#[cfg(not(target_arch = "wasm32"))]
impl Logging {
    /// The session ended without crashing: the next launch offers nothing
    /// to report. Dropping the log flushes the file.
    pub fn exit_cleanly(mut self) {
        if let Some(marker) = self.marker.take() {
            marker.release();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Logging {
    fn drop(&mut self) {
        flush_writers();
    }
}

/// The writers' workers, kept where a panic can reach them too: dropping
/// them writes out every line queued.
#[cfg(not(target_arch = "wasm32"))]
static WRITERS: std::sync::Mutex<Option<Guards>> = std::sync::Mutex::new(None);

/// Writes out every line queued, and stops the writers.
#[cfg(not(target_arch = "wasm32"))]
fn flush_writers() {
    // Taken out first: a worker's drop must not run under the lock.
    let writers = utils::lock(&WRITERS).take();
    drop(writers);
}

/// [`flush_writers`] from a dying process: skipped if the lock is held,
/// rather than waiting on a thread that may be the one that crashed.
#[cfg(not(target_arch = "wasm32"))]
fn flush_writers_unless_busy() {
    let writers = WRITERS
        .try_lock()
        .ok()
        .and_then(|mut writers| writers.take());
    drop(writers);
}

/// What the `log.verbose` debug option switches: our own crates at `debug`,
/// third parties untouched.
pub fn set_verbose(on: bool) {
    if let Some(handle) = FILTER.get() {
        // Fails only if the subscriber is gone, at exit.
        let _ = handle.reload(filter(on));
    }
}

/// What the log's layers add to their filter: events only, since a span is a
/// timing scope, which only the scope recorder enables (`232-Timing Scopes.md`).
#[cfg(not(target_arch = "wasm32"))]
fn events_only() -> FilterFn<impl Fn(&Metadata<'_>) -> bool> {
    filter_fn(|metadata| metadata.is_event())
}

fn filter(verbose: bool) -> EnvFilter {
    // `RUST_LOG` wins over both, for a dev who wants something specific.
    if let Ok(filter) = EnvFilter::try_from_default_env() {
        return filter;
    }
    let ours = if verbose { "debug" } else { "info" };
    let directives = std::iter::once("info".to_owned())
        .chain(OUR_TARGETS.iter().map(|target| format!("{target}={ours}")))
        .chain(
            // Loro describes every block it encodes at `info`: each save.
            [
                "wgpu",
                "wgpu_core",
                "wgpu_hal",
                "naga",
                "winit",
                "loro_internal",
            ]
            .iter()
            .map(|target| format!("{target}=warn")),
        );
    EnvFilter::new(directives.collect::<Vec<_>>().join(","))
}

/// Our crates, and `coollab::*` - the sink's own lines and the native output
/// capture's: the log's targets that are not a library's.
const OUR_TARGETS: &[&str] = &[
    "coollab",
    "editor",
    "runtime",
    "compiler",
    "coollab_formats",
    "coollab_scenes",
    "scene_format",
    "isf",
    "image_file",
    "glsl_utils",
    "egui_noodle",
    "editor_session",
    "machine_info",
    "persistence",
    "profiler",
    "tasks",
    "utils",
    "values",
    "variables",
];

#[cfg(not(target_arch = "wasm32"))]
type Guards = Vec<tracing_appender::non_blocking::WorkerGuard>;

#[cfg(not(target_arch = "wasm32"))]
/// Where the log's console output goes.
#[cfg(not(target_arch = "wasm32"))]
enum Console {
    /// The process's stdout, as it is.
    Stdout,
    /// The console stdout was before it was captured into the log.
    Captured(std::fs::File),
    /// There was none: a released Windows build.
    None,
}

#[cfg(not(target_arch = "wasm32"))]
fn console_layer<S>(console: Console, guards: &mut Guards) -> Option<impl Layer<S>>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    let (writer, guard) = match console {
        // A released Windows build has no console to write to.
        Console::Stdout if cfg!(all(windows, not(debug_assertions))) => return None,
        Console::Stdout => tracing_appender::non_blocking(std::io::stdout()),
        Console::Captured(file) => tracing_appender::non_blocking(file),
        Console::None => return None,
    };
    guards.push(guard);
    Some(
        fmt::layer()
            .event_format(line_format::LineFormat)
            .with_writer(writer)
            // Already printed on the console as they were, by `stdio`.
            .with_filter(tracing_subscriber::filter::filter_fn(|metadata| {
                !matches!(metadata.target(), "coollab::stdout" | "coollab::stderr")
            })),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn file_layer<S>(
    directory: &Path,
    guards: &mut Guards,
) -> Result<(
    impl Layer<S>,
    LogSession,
    Option<utils::RunningLock>,
    Vec<Error>,
)>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    std::fs::create_dir_all(directory)
        .with_context(|| format!("could not create the log folder '{}'", directory.display()))?;
    let previous = crash::survey_previous_sessions(directory);
    let exempt: Vec<PathBuf> = previous
        .running
        .iter()
        .chain(&previous.unanswered_crash)
        .cloned()
        .collect();
    let mut warnings = files::prune(directory, &exempt)?;
    let writer =
        files::SizeRollingWriter::start(directory, chrono::Local::now(), std::process::id())?;
    let file = writer.first_part().to_owned();
    // Without a marker the log still runs: only crash detection is lost, on
    // a disk that refuses locks (some network shares).
    let marker = match crash::mark_session_started(&file) {
        Ok(marker) => Some(marker),
        Err(error) => {
            warnings.push(error.fix("keep the log folder on a local disk"));
            None
        }
    };
    let writer = redact::Redacting::new(writer, dirs::home_dir());
    let (writer, guard) = tracing_appender::non_blocking::NonBlockingBuilder::default()
        .lossy(false)
        .finish(writer);
    guards.push(guard);
    let layer = fmt::layer()
        .event_format(line_format::LineFormat)
        .with_ansi(false)
        .with_writer(writer);
    Ok((
        layer,
        LogSession {
            file,
            unanswered_crash: previous.unanswered_crash,
        },
        marker,
        warnings,
    ))
}

#[cfg(test)]
mod tests {
    use super::OUR_TARGETS;

    /// A crate of ours left out logs its diagnostics at a library's level,
    /// so `log.verbose` never shows them.
    #[test]
    fn every_path_dependency_of_the_editor_is_one_of_our_targets() {
        let manifest: toml::Table = include_str!("../../Cargo.toml").parse().unwrap();
        let mut tables = vec![&manifest["dependencies"]];
        if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
            tables.extend(
                targets
                    .values()
                    .filter_map(|target| target.get("dependencies")),
            );
        }
        for table in tables {
            for (name, dependency) in table.as_table().unwrap() {
                if dependency.get("path").is_some() {
                    let target = name.replace('-', "_");
                    assert!(OUR_TARGETS.contains(&target.as_str()), "{target}");
                }
            }
        }
    }
}
