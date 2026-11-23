//! What native libraries print - FFmpeg, assimp, the NDI SDK, ALSA - goes
//! straight to the process's stdout and stderr, which `tracing` never sees
//! and a released Windows build has no console for. Both are redirected into
//! pipes at startup, and a thread copies each line into the log
//! (`[stdout]` / `[stderr]`), and on to the console there was, if any.
//!
//! This rewires the C runtime's file descriptors 1 and 2, which only FFI can
//! do: hence the `unsafe` here.
#![expect(
    unsafe_code,
    reason = "redirecting the C runtime's stdout and stderr is only possible through FFI"
)]

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use utils::{Error, Result, internal_error};

/// The two streams captured. What is left of the console the process had,
/// for the log's own console output: writing it to stdout now would feed
/// the pipe back into the log.
pub struct Captured {
    /// `None` when the process had no stdout (a released Windows build).
    pub console: Option<File>,
}

/// Redirects stdout and stderr into the log. Called once, before anything
/// prints; the log must be installed for the lines to land anywhere.
pub fn capture() -> Result<Captured> {
    let console = capture_stream(1, "coollab::stdout")?;
    // The log's own console output goes to stdout's original only.
    capture_stream(2, "coollab::stderr")?;
    Ok(Captured { console })
}

/// Redirects `fd` into a pipe whose lines a thread logs under `target` and
/// forwards to the original. Returns the original, if `fd` had one.
fn capture_stream(fd: i32, target: &'static str) -> Result<Option<File>> {
    let original = os::duplicate(fd);
    let (read_end, write_end) = os::pipe()?;
    os::replace(write_end, fd)?;
    let mut forward = original.as_ref().and_then(|file| file.try_clone().ok());
    std::thread::Builder::new()
        .name(format!("{target} capture"))
        .spawn(move || {
            for line in BufReader::new(read_end).split(b'\n') {
                // The pipe closes only when the process ends.
                let Ok(line) = line else { return };
                if let Some(console) = &mut forward {
                    // A console gone mid-session takes nothing from the log.
                    let _ = console
                        .write_all(&line)
                        .and_then(|()| console.write_all(b"\n"));
                }
                let text = String::from_utf8_lossy(&line);
                let text = text.trim_end_matches('\r');
                // Two macros: tracing needs the target at the call site.
                if target == "coollab::stdout" {
                    tracing::info!(target: "coollab::stdout", "{text}");
                } else {
                    tracing::info!(target: "coollab::stderr", "{text}");
                }
            }
        })
        .map_err(Error::from)?;
    Ok(original)
}

#[cfg(unix)]
mod os {
    use super::*;
    use std::os::fd::FromRawFd;

    /// A copy of `fd` as it is now, `None` if it is not open.
    pub fn duplicate(fd: i32) -> Option<File> {
        // SAFETY: `dup` has no memory effects; a valid result is a new fd we own.
        let copy = unsafe { libc::dup(fd) };
        // SAFETY: `copy` was just returned by `dup`, so it is open and unowned.
        (copy >= 0).then(|| unsafe { File::from_raw_fd(copy) })
    }

    /// The read end as a `File`, and the write end's fd.
    pub fn pipe() -> Result<(File, i32)> {
        let mut fds = [0; 2];
        // SAFETY: `fds` is the two-int array `pipe` writes into.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(Error::from(std::io::Error::last_os_error())
                .internal_context("could not create a pipe for the log"));
        }
        // SAFETY: `fds[0]` was just opened by `pipe`, and nothing else owns it.
        Ok((unsafe { File::from_raw_fd(fds[0]) }, fds[1]))
    }

    /// Makes `target` refer to `source`'s pipe, and closes `source`.
    pub fn replace(source: i32, target: i32) -> Result<()> {
        // SAFETY: both are open fds; `dup2` closes whatever `target` was.
        let replaced = unsafe { libc::dup2(source, target) };
        // SAFETY: `source` is ours, and `target` now holds its own reference.
        unsafe { libc::close(source) };
        if replaced < 0 {
            return Err(internal_error!(
                "could not redirect fd {target} into the log: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::io::{FromRawHandle, RawHandle};
    use utils::OptionExt;

    /// The C runtime's binary mode, so a line keeps its bytes.
    const O_BINARY: i32 = 0x8000;
    const PIPE_BYTES: u32 = 64 * 1024;

    /// A file of the C runtime's `fd`, which keeps its own handle open.
    fn file_of(fd: i32) -> Option<File> {
        // SAFETY: `get_osfhandle` only reads the runtime's table.
        let handle = unsafe { libc::get_osfhandle(fd) };
        // SAFETY: `fd` is a descriptor we own, whose handle nothing else closes.
        (handle != -1 && handle != 0).then(|| unsafe { File::from_raw_handle(handle as RawHandle) })
    }

    /// A copy of `fd` as it is now, `None` if it is not open (a GUI process
    /// has no stdout).
    pub fn duplicate(fd: i32) -> Option<File> {
        // SAFETY: `_dup` has no memory effects; a valid result is a new fd we own.
        let copy = unsafe { libc::dup(fd) };
        if copy < 0 {
            return None;
        }
        file_of(copy)
    }

    /// The read end as a `File`, and the write end's fd.
    pub fn pipe() -> Result<(File, i32)> {
        let mut fds = [0; 2];
        // SAFETY: `fds` is the two-int array `_pipe` writes into.
        if unsafe { libc::pipe(fds.as_mut_ptr(), PIPE_BYTES, O_BINARY) } != 0 {
            return Err(Error::from(std::io::Error::last_os_error())
                .internal_context("could not create a pipe for the log"));
        }
        let read_end = file_of(fds[0]).internal_context("the log's pipe has no handle")?;
        Ok((read_end, fds[1]))
    }

    /// Makes `target` refer to `source`'s pipe. `source` stays open: its
    /// handle is the one `target` now shares.
    pub fn replace(source: i32, target: i32) -> Result<()> {
        // SAFETY: both are runtime fds; `_dup2` closes whatever `target` was,
        // and also points the console's standard handle at it in a console
        // process.
        if unsafe { libc::dup2(source, target) } != 0 {
            return Err(internal_error!(
                "could not redirect fd {target} into the log: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            utils::lock(&self.0).extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A native library writing to the C runtime's stdout ends up in the
    /// log. Ignored: it rewires the test process's own stdout and installs a
    /// global subscriber, so it runs alone -
    /// `cargo test -p editor stdio -- --ignored`.
    #[test]
    #[ignore]
    fn what_a_native_library_prints_reaches_the_log() {
        let buffer = Buffer::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer({
                let buffer = buffer.clone();
                move || buffer.clone()
            })
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
        capture().unwrap();

        let line = b"printed by C\n";
        // SAFETY: writes `line`'s bytes to fd 1, as a C library would.
        #[cfg(unix)]
        unsafe {
            libc::write(1, line.as_ptr().cast(), line.len());
        }
        // SAFETY: as above.
        #[cfg(windows)]
        unsafe {
            libc::write(1, line.as_ptr().cast(), line.len() as u32);
        }

        let started = std::time::Instant::now();
        loop {
            let text = String::from_utf8_lossy(&utils::lock(&buffer.0)).into_owned();
            if text.contains("printed by C") {
                assert!(text.contains("coollab::stdout"), "{text}");
                return;
            }
            assert!(started.elapsed().as_secs() < 5, "not logged: {text:?}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
