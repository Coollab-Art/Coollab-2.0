use notify::{Config, PollWatcher, RecursiveMode};
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use walkdir::WalkDir;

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
    pub fn new(
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
        extensions: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> notify::Result<Self> {
        // TODO debug assertion to make sure extensions don't start with a .
        let (sender, receiver) = channel();
        let mut watcher =
            PollWatcher::new(sender.clone(), Config::default().with_manual_polling())?;

        for path in paths {
            notify::Watcher::watch(&mut watcher, path.as_ref(), RecursiveMode::Recursive)?;
            // Force triggering an initial "Added" event for all files
            for entry in WalkDir::new(path.as_ref()) {
                let Ok(entry) = entry else { continue }; // TODO report the error
                let _/* TODO report the error */ = sender.send(Ok(notify::Event::new(notify::EventKind::Create(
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

    pub fn for_each_event(&mut self, mut callback: impl FnMut(&Path, Event)) {
        self.receiver
            .try_iter()
            .flatten()
            .filter(|e| !e.paths.is_empty())
            .filter(|e| {
                if let Some(ext) = e.paths.first().unwrap().extension() {
                    return self.extensions.contains(&ext.to_os_string());
                };
                false
            })
            .for_each(|e| match e.kind {
                notify::EventKind::Any => (),
                notify::EventKind::Access(_) => (),
                notify::EventKind::Create(_) => (callback)(e.paths.first().unwrap(), Event::Added),
                notify::EventKind::Modify(_) => {
                    (callback)(e.paths.first().unwrap(), Event::Changed)
                }
                notify::EventKind::Remove(_) => {
                    (callback)(e.paths.first().unwrap(), Event::Removed)
                }
                notify::EventKind::Other => (),
            });
    }
}
