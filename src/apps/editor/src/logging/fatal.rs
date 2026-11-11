//! A hard crash - a segfault in a C library, an abort - kills the process
//! without the panic hook, and the lines still queued for the log file's
//! writer would die with it: the last ones, which say what led to the crash.
//! These handlers write them out first, then let the crash go on as it would
//! have. Nothing runs until the process is dying.
#![expect(
    unsafe_code,
    reason = "signal handlers and Windows exception filters are only reachable through FFI"
)]

use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the first fatal handler: a crash that crashes again while writing
/// the log out must not try a second time.
static FLUSHING: AtomicBool = AtomicBool::new(false);

/// Writes the queued lines out on a hard crash. Call once, after the log is
/// set up.
pub fn install_fatal_handlers() {
    platform::install();
}

fn flush_once() {
    if !FLUSHING.swap(true, Ordering::SeqCst) {
        super::flush_writers_unless_busy();
    }
}

#[cfg(unix)]
mod platform {
    use std::sync::OnceLock;

    const SIGNALS: [libc::c_int; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];

    /// What each signal did before, put back once the log is written: the
    /// crash then goes on as it would have - Rust's stack-overflow message
    /// included, which is the handler it finds for `SIGSEGV`.
    static PREVIOUS: OnceLock<Vec<(libc::c_int, libc::sigaction)>> = OnceLock::new();

    pub fn install() {
        let mut previous = Vec::new();
        for signal in SIGNALS {
            // SAFETY: a zeroed `sigaction` is a valid "no handler" value, and
            // `sigaction` only reads `action` and writes `old`.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = on_fatal_signal as *const () as libc::sighandler_t;
                // On the thread's alternate stack, which Rust sets up: a stack
                // overflow has no stack left to run a handler on.
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut action.sa_mask);
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, &action, &mut old) == 0 {
                    previous.push((signal, old));
                }
            }
        }
        let _ = PREVIOUS.set(previous);
    }

    extern "C" fn on_fatal_signal(
        signal: libc::c_int,
        _info: *mut libc::siginfo_t,
        _context: *mut libc::c_void,
    ) {
        super::flush_once();
        // Returning re-runs the faulting instruction, or lets `abort` go on,
        // now under the previous handler.
        match PREVIOUS
            .get()
            .and_then(|previous| previous.iter().find(|(saved, _)| *saved == signal))
        {
            // SAFETY: `old` is what `sigaction` handed back for this signal.
            Some((_, old)) => unsafe {
                libc::sigaction(signal, old, std::ptr::null_mut());
            },
            // A crash before the previous handlers were recorded: the
            // default action, or returning would fault again forever.
            // SAFETY: setting a signal's default action has no precondition.
            None => unsafe {
                libc::signal(signal, libc::SIG_DFL);
            },
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
        SetUnhandledExceptionFilter,
    };

    /// The filter installed before ours, which ours passes the crash on to.
    static PREVIOUS: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

    pub fn install() {
        // SAFETY: both only register a function pointer; nothing is read.
        unsafe {
            let previous = SetUnhandledExceptionFilter(Some(on_unhandled_exception));
            let _ = PREVIOUS.set(previous);
            // A C library's `abort` raises `SIGABRT` through the C runtime,
            // not an exception. (Rust's own abort is a fail-fast, which no
            // handler sees - but a panic goes through the panic hook first.)
            libc::signal(libc::SIGABRT, on_abort as *const () as libc::sighandler_t);
        }
    }

    unsafe extern "system" fn on_unhandled_exception(exception: *const EXCEPTION_POINTERS) -> i32 {
        super::flush_once();
        match PREVIOUS.get().copied().flatten() {
            // SAFETY: the filter that was installed, handed the same exception.
            Some(previous) => unsafe { previous(exception) },
            None => EXCEPTION_CONTINUE_SEARCH,
        }
    }

    extern "C" fn on_abort(_signal: libc::c_int) {
        // Returning lets `abort` end the process.
        super::flush_once();
    }
}
