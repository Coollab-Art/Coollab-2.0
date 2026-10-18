//! The editor's log: one file per session, with the same entries as the
//! console, a header saying what build runs on what machine, and a marker
//! that says whether the last session ended cleanly. The file is the one
//! record a bug report relies on, and what `log.read` reads for an agent.
//! Native only: a browser has no file to write, so there the console is all
//! there is.

mod command_log;
#[cfg(not(target_arch = "wasm32"))]
mod crash;
#[cfg(not(target_arch = "wasm32"))]
mod files;
#[cfg(not(target_arch = "wasm32"))]
mod line_format;
#[cfg(not(target_arch = "wasm32"))]
mod redact;
#[cfg(not(target_arch = "wasm32"))]
mod system_info;
mod tasks;
#[cfg(test)]
mod test_support;

pub use command_log::CommandLog;
#[cfg(not(target_arch = "wasm32"))]
pub use crash::install_panic_hook;
#[cfg(not(target_arch = "wasm32"))]
pub use files::parts_of;
#[cfg(not(target_arch = "wasm32"))]
pub use line_format::entry_level;
#[cfg(not(target_arch = "wasm32"))]
pub use system_info::system_info;
pub use tasks::log_task_event;

#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
use tracing_subscriber::filter::EnvFilter;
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

/// Keeps the writers' workers alive: dropping it flushes and ends them, so
/// it lives until the app exits ([`Logging::exit_cleanly`]).
#[cfg(not(target_arch = "wasm32"))]
pub struct Logging {
    _guards: Guards,
    pub session: Option<LogSession>,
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
/// file goes; `None` logs to the console only (a test, a browser).
///
/// Every layer shares one filter, so the console and the file get the same
/// entries. The console writer is lossy - a slow terminal drops lines rather
/// than stalling a frame - and the file's is not.
#[cfg(not(target_arch = "wasm32"))]
pub fn init(log_directory: Option<&Path>) -> Result<Logging> {
    let (filter, handle) = reload::Layer::new(filter(false));
    let mut guards = Vec::new();
    let stdout = console_layer(&mut guards);
    let (file, session, marker, warnings) = match log_directory {
        Some(directory) => {
            let (layer, session, marker, warnings) = file_layer(directory, &mut guards)?;
            (Some(layer), Some(session), marker, warnings)
        }
        None => (None, None, None, Vec::new()),
    };
    tracing_subscriber::registry()
        .with(filter)
        .with(stdout)
        .with(file)
        .try_init()
        .internal_context("a global tracing subscriber was already installed")?;
    // Only the installed filter's handle: one kept from an init that failed
    // would switch a filter nothing reads.
    let _ = FILTER.set(handle);
    Ok(Logging {
        _guards: guards,
        session,
        marker,
        warnings,
    })
}

#[cfg(not(target_arch = "wasm32"))]
impl Logging {
    /// The session ended without crashing: the next launch offers nothing
    /// to report. Dropping the log flushes the file.
    pub fn exit_cleanly(self) {
        if let Some(marker) = self.marker {
            marker.release();
        }
    }
}

/// What the `log.verbose` debug option switches: our own crates at `debug`,
/// third parties untouched.
pub fn set_verbose(on: bool) {
    if let Some(handle) = FILTER.get() {
        // Fails only if the subscriber is gone, at exit.
        let _ = handle.reload(filter(on));
    }
}

fn filter(verbose: bool) -> EnvFilter {
    // `RUST_LOG` wins over both, for a dev who wants something specific.
    if let Ok(filter) = EnvFilter::try_from_default_env() {
        return filter;
    }
    let ours = if verbose { "debug" } else { "info" };
    let directives = [
        "info".to_owned(),
        format!("editor={ours}"),
        format!("coollab={ours}"),
        format!("runtime={ours}"),
        format!("compiler={ours}"),
        format!("compiler_frontend={ours}"),
        format!("egui_noodle={ours}"),
        format!("editor_session={ours}"),
        format!("tasks={ours}"),
        format!("utils={ours}"),
        format!("values={ours}"),
        format!("variables={ours}"),
        "wgpu=warn".to_owned(),
        "wgpu_core=warn".to_owned(),
        "wgpu_hal=warn".to_owned(),
        "naga=warn".to_owned(),
        "winit=warn".to_owned(),
    ];
    EnvFilter::new(directives.join(","))
}

#[cfg(not(target_arch = "wasm32"))]
type Guards = Vec<tracing_appender::non_blocking::WorkerGuard>;

#[cfg(not(target_arch = "wasm32"))]
fn console_layer<S>(guards: &mut Guards) -> Option<impl Layer<S>>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    // A released Windows build has no console to write to.
    if cfg!(all(windows, not(debug_assertions))) {
        return None;
    }
    let (writer, guard) = tracing_appender::non_blocking(std::io::stdout());
    guards.push(guard);
    Some(
        fmt::layer()
            .event_format(line_format::LineFormat)
            .with_writer(writer),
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
