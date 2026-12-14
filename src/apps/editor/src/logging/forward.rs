//! What a library reports only as a log line - wgpu, winit, cpal and the
//! like have no `Result` to give us - kept for the error sink as well as
//! written to the log. Our own crates never warn (`guidelines/GENERAL.md`),
//! and the sink's own lines are its output, so only the others' are kept.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::fmt::FormatFields;
use tracing_subscriber::fmt::format::{DefaultFields, Writer};
use tracing_subscriber::layer::Context;

/// How many events wait for the sink at most: a library repeating one every
/// frame must not grow this without bound.
const KEPT: usize = 100;

/// A warning or an error a library logged.
#[derive(Clone, Debug)]
pub struct LibraryEvent {
    pub level: Level,
    /// Where it comes from: `wgpu_core::device::resource`, ...
    pub target: String,
    pub message: String,
}

/// Where the layer keeps the events, for the sink to take: one per
/// subscriber, so a test's subscriber keeps its own.
#[derive(Clone, Default)]
pub struct LibraryEvents(Arc<Mutex<VecDeque<LibraryEvent>>>);

impl LibraryEvents {
    /// The events logged since the last call, oldest first.
    pub fn take(&self) -> Vec<LibraryEvent> {
        utils::lock(&self.0).drain(..).collect()
    }
}

/// Keeps every library's warning and error in its [`LibraryEvents`].
pub struct ForwardLibraryEvents(pub LibraryEvents);

impl<S: Subscriber> Layer<S> for ForwardLibraryEvents {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        // `ERROR` is the smallest level, so this keeps `WARN` and `ERROR`.
        if *metadata.level() > Level::WARN || is_ours(metadata.target()) {
            return;
        }
        // As the log line writes them: the message, then `name=value`.
        let mut message = String::new();
        let _ = DefaultFields::new().format_fields(Writer::new(&mut message), event);
        let mut queue = utils::lock(&self.0.0);
        if queue.len() == KEPT {
            queue.pop_front();
        }
        queue.push_back(LibraryEvent {
            level: *metadata.level(),
            target: metadata.target().to_owned(),
            message,
        });
    }
}

fn is_ours(target: &str) -> bool {
    let crate_name = target.split("::").next().unwrap_or(target);
    super::OUR_TARGETS.contains(&crate_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn only_a_library_s_warnings_and_errors_are_kept() {
        let events = LibraryEvents::default();
        let subscriber = tracing_subscriber::registry().with(ForwardLibraryEvents(events.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: "wgpu_core::device", "a validation warning");
            tracing::error!(target: "winit", code = 3, "an error");
            tracing::info!(target: "wgpu_core", "information, not a problem");
            tracing::warn!(target: "coollab::error", "the sink's own line");
            tracing::warn!(target: "control::devices::audio", "one of our crates");
        });
        let events = events.take();
        let messages: Vec<&str> = events.iter().map(|event| event.message.as_str()).collect();
        assert_eq!(messages, ["a validation warning", "an error code=3"]);
        assert_eq!(events[1].level, Level::ERROR);
    }
}
