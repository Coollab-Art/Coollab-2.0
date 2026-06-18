use notify::{Config, PollWatcher, RecursiveMode};
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use walkdir::WalkDir;

/// Polling-based recursive folder watcher filtered by file extension.
/// Initial state is delivered as `Event::Added` for every existing file (so
/// callers don't need a separate "scan once" pass before going into
/// watch-and-react mode).
pub struct Watcher {
    watcher: PollWatcher,
    receiver: Receiver<notify::Result<notify::Event>>,
    extensions: Vec<OsString>,
}

pub enum Event {
    Added,
    Changed,
    Removed,
}

impl Watcher {
    /// Watch every path in `paths` recursively, emitting events only for files
    /// whose extension is in `extensions` (extensions must NOT include the
    /// leading `.`). Each existing file is reported as `Event::Added` before
    /// any real filesystem change — call `poll()` then `for_each_event()` to
    /// consume that initial batch.
    pub fn new(
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
        extensions: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> notify::Result<Self> {
        // TODO(Utils) debug assertion to make sure extensions don't start with a .
        let (sender, receiver) = channel();
        let mut watcher =
            PollWatcher::new(sender.clone(), Config::default().with_manual_polling())?;

        for path in paths {
            notify::Watcher::watch(&mut watcher, path.as_ref(), RecursiveMode::Recursive)?;
            // Force triggering an initial "Added" event for all files
            for entry in WalkDir::new(path.as_ref()) {
                let Ok(entry) = entry else { continue }; // TODO(Utils) report the error
                let _/* TODO(Utils) report the error */ = sender.send(Ok(notify::Event::new(notify::EventKind::Create(
                    notify::event::CreateKind::File,
                ))
                .add_path(entry.path().into())));
            }
        }

        Ok(Watcher {
            watcher,
            receiver,
            extensions: extensions.into_iter().map(|e| e.into()).collect(),
        })
    }

    pub fn poll(&self) -> notify::Result<()> {
        self.watcher.poll()
    }

    /// Drain pending events and invoke `callback(path, event)` for each one
    /// whose extension matches the configured filter. Non-matching events are
    /// dropped silently. Call `poll()` first to actually push events into the
    /// queue.
    pub fn for_each_event(&mut self, mut callback: impl FnMut(&Path, Event)) {
        for event_result in self.receiver.try_iter() {
            let Ok(event) = event_result else { continue };
            let Some(path) = event.paths.first() else {
                continue;
            };
            let Some(extension) = path.extension() else {
                continue;
            };
            if !self.extensions.contains(&extension.to_os_string()) {
                continue;
            }
            let kind = match event.kind {
                notify::EventKind::Create(_) => Event::Added,
                notify::EventKind::Modify(_) => Event::Changed,
                notify::EventKind::Remove(_) => Event::Removed,
                notify::EventKind::Any
                | notify::EventKind::Access(_)
                | notify::EventKind::Other => continue,
            };
            callback(path, kind);
        }
    }
}
