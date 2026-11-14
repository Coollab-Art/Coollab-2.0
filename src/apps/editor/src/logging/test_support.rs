//! Capturing what the log writes, for the tests that check it.

use super::line_format::LineFormat;
use benchmark::ScopeRecorder;
use std::sync::{Arc, Mutex};
use tracing::subscriber::DefaultGuard;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{FilterExt, filter_fn};
use tracing_subscriber::layer::SubscriberExt;
use utils::lock;

/// Collects what a layer writes.
#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        lock(&self.0).extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Buffer {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Buffer {
        self.clone()
    }
}

/// What this thread logs while it lives, as the log file would hold it:
/// the same lines, behind the same filter. Another thread's lines - a
/// worker lane's task - are not in it.
pub struct LogCapture {
    buffer: Buffer,
    /// Timing this thread's scopes, as the editor's own subscriber does.
    pub scope_recorder: ScopeRecorder,
    _guard: DefaultGuard,
}

impl LogCapture {
    pub fn start() -> Self {
        let buffer = Buffer::default();
        let scope_recorder = ScopeRecorder::new();
        let subscriber = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .event_format(LineFormat)
                    .with_ansi(false)
                    .with_writer(buffer.clone())
                    .with_filter(super::filter(false).and(filter_fn(|metadata| metadata.is_event()))),
            )
            .with(scope_recorder.layer());
        Self {
            buffer,
            scope_recorder,
            _guard: tracing::subscriber::set_default(subscriber),
        }
    }

    pub fn text(&self) -> String {
        String::from_utf8(lock(&self.buffer.0).clone()).unwrap()
    }
}

/// What `callback` logs, as the log file would hold it.
pub fn logged(callback: impl FnOnce()) -> String {
    let capture = LogCapture::start();
    callback();
    capture.text()
}
