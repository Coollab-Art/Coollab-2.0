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

impl Watcher {
    pub fn new(
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
        extensions: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> notify::Result<Self> {
        let (sender, receiver) = channel();
        let mut watcher =
            PollWatcher::new(sender.clone(), Config::default().with_manual_polling())?;

        for path in paths {
            notify::Watcher::watch(&mut watcher, path.as_ref(), RecursiveMode::Recursive)?;
            // Force triggering an initial "Added" event for all files
            for entry in WalkDir::new(path.as_ref()) {
                let entry = entry.unwrap();
                sender
                    .send(Ok(notify::Event::new(notify::EventKind::Create(
                        notify::event::CreateKind::File,
                    ))
                    .add_path(entry.path().into())))
                    .unwrap();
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

    pub fn for_each_event(
        &mut self,
        added: impl Fn(&Path),
        modified: impl Fn(&Path),
        removed: impl Fn(&Path),
    ) {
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
                notify::EventKind::Create(_) => (added)(e.paths.first().unwrap()),
                notify::EventKind::Modify(_) => (modified)(e.paths.first().unwrap()),
                notify::EventKind::Remove(_) => (removed)(e.paths.first().unwrap()),
                notify::EventKind::Other => (),
            });
    }
}
