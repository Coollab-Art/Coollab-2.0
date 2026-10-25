//! Whether a session ended cleanly. Each session creates a `<log>.running`
//! marker beside its log and holds an OS lock on it while it runs; a clean
//! exit removes it. The OS releases the lock whenever the process ends, so a
//! panic *and* a hard crash (a segfault in a C library, an abort) both leave
//! an unlocked marker behind. The next launch tries to lock each marker: one
//! it can lock is a crash, whose log it offers to report; one it can't is
//! another editor, open at the same time, whose log must not be pruned from
//! under it. See `204-Error Reporting.md`.

use std::path::{Path, PathBuf};
use utils::{Result, RunningLock, is_lock_held};

const RUNNING_EXTENSION: &str = "running";
/// Names the log of a crashed session nobody has reported or dismissed yet.
const UNANSWERED: &str = "unanswered-crash";

/// What the sessions before this one left behind.
#[derive(Debug, Default, PartialEq)]
pub struct PreviousSessions {
    /// The first part of the last crashed session's log, until the crash is
    /// answered.
    pub unanswered_crash: Option<PathBuf>,
    /// The first part of every other editor's log that is still running.
    pub running: Vec<PathBuf>,
}

/// Reads the markers the sessions before this one left: a crashed one's log
/// becomes the one to report until [`answer_crash`] is called.
pub fn survey_previous_sessions(directory: &Path) -> PreviousSessions {
    let mut markers: Vec<PathBuf> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == RUNNING_EXTENSION)
        })
        .collect();
    // By name, so by start time: the newest crash is the one kept.
    markers.sort();
    let mut running = Vec::new();
    for marker in markers {
        let log = marker.with_extension("log");
        if is_lock_held(&marker) {
            running.push(log);
            continue;
        }
        // Whatever fails here fails again at the next launch, which offers
        // the same crash: nothing is lost by carrying on.
        let _ = std::fs::write(directory.join(UNANSWERED), log.display().to_string());
        let _ = std::fs::remove_file(&marker);
    }
    let unanswered_crash = std::fs::read_to_string(directory.join(UNANSWERED))
        .ok()
        .map(|log| PathBuf::from(log.trim()))
        .filter(|log| log.exists());
    PreviousSessions {
        unanswered_crash,
        running,
    }
}

/// This session's marker, locked for as long as it runs.
pub fn mark_session_started(log: &Path) -> Result<RunningLock> {
    RunningLock::acquire(&log.with_extension(RUNNING_EXTENSION))
}

/// The crash was reported, or dismissed: its log is no longer exempt from
/// pruning, and the crash prompt is not shown again.
pub fn answer_crash(directory: &Path) {
    let _ = std::fs::remove_file(directory.join(UNANSWERED));
}

/// Logs a panic - its message, where, which thread, and a backtrace - before
/// the default hook prints it, then ends the process, the log flushed and
/// the crash marker left, whichever thread panicked: a panic is a bug, and
/// nothing goes on running on what it left behind (`192-Task System.md`).
/// From here rather than by unwinding: unwinding out of winit's event loop
/// left the process hanging, its window gone, and the task system turns a
/// task's panic into its error, which only this keeps from being survived.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let thread = std::thread::current();
        let location = panic
            .location()
            .map(|location| location.to_string())
            .unwrap_or_else(|| "an unknown location".to_owned());
        tracing::error!(
            target: "coollab::panic",
            "thread '{}' panicked at {location}: {}\n{}",
            thread.name().unwrap_or("<unnamed>"),
            utils::panic_message(panic.payload()),
            std::backtrace::Backtrace::force_capture()
        );
        previous(panic);
        // Not waiting on a lock the panicking thread may hold.
        super::flush_writers_unless_busy();
        std::process::exit(101);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log_in(directory: &Path, name: &str) -> PathBuf {
        let log = directory.join(name);
        std::fs::write(&log, "").unwrap();
        log
    }

    #[test]
    fn a_marker_left_behind_names_the_crashed_log_until_answered() {
        let directory = tempfile::tempdir().unwrap();
        let log = log_in(directory.path(), "coollab-2026-10-11_14-03-22_p1.log");
        mark_session_started(&log).unwrap().release();
        assert_eq!(
            survey_previous_sessions(directory.path()),
            PreviousSessions::default()
        );

        // A crash: the marker's lock goes with the process, the marker stays.
        drop(mark_session_started(&log).unwrap());
        let crashed = PreviousSessions {
            unanswered_crash: Some(log.clone()),
            running: Vec::new(),
        };
        assert_eq!(survey_previous_sessions(directory.path()), crashed);
        // And the launch after that, while nobody answered.
        assert_eq!(survey_previous_sessions(directory.path()), crashed);
        answer_crash(directory.path());
        assert_eq!(
            survey_previous_sessions(directory.path()),
            PreviousSessions::default()
        );
    }

    /// Two editors open at once: neither takes the other for a crash, and
    /// the first one's clean exit leaves the second one's marker alone.
    #[test]
    fn an_editor_still_running_is_not_a_crash() {
        let directory = tempfile::tempdir().unwrap();
        let first = log_in(directory.path(), "coollab-2026-10-11_14-03-22_p1.log");
        let second = log_in(directory.path(), "coollab-2026-10-11_14-03-22_p2.log");
        let first_marker = mark_session_started(&first).unwrap();
        let second_marker = mark_session_started(&second).unwrap();
        let surveyed = survey_previous_sessions(directory.path());
        assert_eq!(surveyed.unanswered_crash, None);
        assert_eq!(surveyed.running, [first.clone(), second.clone()]);

        first_marker.release();
        drop(second_marker);
        let surveyed = survey_previous_sessions(directory.path());
        assert_eq!(surveyed.unanswered_crash, Some(second));
    }
}
