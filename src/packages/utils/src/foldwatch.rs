//! Watches folders for files of given extensions, or a set of files, two ways
//! at once: the OS's
//! native watcher reports a change the moment it happens (and calls the
//! `on_change` callback, so a `tasks::Trigger` can be armed from it), and a
//! polling watcher reports, on each `poll`, what the native one missed -
//! which it does when a buffer overflows on Windows, and always
//! on network drives. Both feed one queue, and a change both of them saw is
//! reported once: an event whose file still has the modification time and
//! size last reported for it is dropped. An event only says *something*
//! happened to a path; what is reported is what the file system says now - a
//! file that is gone is `Removed`, whatever the event (a rename reports its
//! old name as modified). What goes wrong - a folder that can't be read, a
//! watch the OS dropped - is reported next to the events, never skipped; a
//! file deleted while a scan read it is no failure, only a removal.
//! See `192-Task System.md`.

use crate::Error;
use notify::{Config, PollWatcher, RecommendedWatcher, RecursiveMode};
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;
use walkdir::WalkDir;

type OnChange = Box<dyn Fn() + Send + Sync>;

/// Recursive folder watcher filtered by file extension. Initial state is
/// delivered as `Event::Added` for every existing file (so callers don't need
/// a separate "scan once" pass before going into watch-and-react mode).
/// Shared between the thread that polls and the one that reads: every method
/// takes `&self`.
pub struct Watcher {
    /// Reports changes as they happen, on its own thread, for as long as it
    /// is held. `None` only in the tests of the poll alone.
    _native: Option<RecommendedWatcher>,
    /// Reports, on `poll`, what `native` missed.
    polling: PollWatcher,
    /// Locked together, so two drains cannot report the same change.
    queue: Mutex<Queue>,
    filter: Arc<Filter>,
    on_change: Arc<OnceLock<OnChange>>,
    /// The folders watched, whose disappearance is an error, unlike a file's.
    folders: Vec<PathBuf>,
}

/// Which of the files in the watched folders are reported.
enum Filter {
    Extensions {
        /// Without the leading `.`.
        extensions: Vec<OsString>,
        /// The folders whose files are not reported.
        excluded: Vec<PathBuf>,
    },
    Files(BTreeSet<PathBuf>),
}

impl Filter {
    fn matches(&self, path: &Path) -> bool {
        match self {
            Filter::Extensions {
                extensions,
                excluded,
            } => {
                path.extension()
                    .is_some_and(|extension| extensions.iter().any(|known| known == extension))
                    && !excluded.iter().any(|folder| path.starts_with(folder))
            }
            Filter::Files(files) => files.contains(path),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Added,
    Changed,
    Removed,
}

impl Watcher {
    /// Watch every path in `paths` recursively, emitting events only for files
    /// whose extension is in `extensions` (extensions must NOT include the
    /// leading `.`). Each existing file is reported as `Event::Added` before
    /// any real filesystem change - call `take_events` to consume that
    /// initial batch.
    pub fn new(
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
        extensions: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> notify::Result<Self> {
        Self::new_excluding(paths, extensions, [])
    }

    /// Like [`Self::new`], leaving out the files under the folders of
    /// `excluded`: what the watcher's owner writes itself.
    pub fn new_excluding(
        paths: impl IntoIterator<Item = impl AsRef<Path>>,
        extensions: impl IntoIterator<Item = impl Into<OsString>>,
        excluded: impl IntoIterator<Item = PathBuf>,
    ) -> notify::Result<Self> {
        // TODO(Utils) debug assertion to make sure extensions don't start with a .
        let filter = Filter::Extensions {
            extensions: extensions.into_iter().map(Into::into).collect(),
            excluded: excluded.into_iter().collect(),
        };
        let folders = paths
            .into_iter()
            .map(|path| (path.as_ref().to_owned(), RecursiveMode::Recursive))
            .collect();
        Self::watching(folders, filter, true)
    }

    /// Watch exactly `files`, through the folders that hold them - not
    /// recursively, and only those that exist: a file in a folder that is
    /// gone is reported if it comes back by the poll alone. Each file that
    /// exists is reported as `Event::Added` first, like [`Self::new`] does.
    pub fn files(files: impl IntoIterator<Item = PathBuf>) -> notify::Result<Self> {
        Self::files_with_native_watcher(files, true)
    }

    fn files_with_native_watcher(
        files: impl IntoIterator<Item = PathBuf>,
        native: bool,
    ) -> notify::Result<Self> {
        let files: BTreeSet<PathBuf> = files.into_iter().collect();
        let folders: BTreeSet<PathBuf> = files
            .iter()
            .filter_map(|file| file.parent())
            .filter(|folder| folder.is_dir())
            .map(Path::to_owned)
            .collect();
        let folders = folders
            .into_iter()
            .map(|folder| (folder, RecursiveMode::NonRecursive))
            .collect();
        Self::watching(folders, Filter::Files(files), native)
    }

    fn watching(
        folders: Vec<(PathBuf, RecursiveMode)>,
        filter: Filter,
        native: bool,
    ) -> notify::Result<Self> {
        let (sender, receiver) = channel();
        let on_change: Arc<OnceLock<OnChange>> = Arc::new(OnceLock::new());
        let filter = Arc::new(filter);
        let resolved = Arc::new(ResolvedFolders::of(folders.iter().map(|(path, _)| path)));
        let folder_paths = folders.iter().map(|(path, _)| path.clone()).collect();
        let handler = |sender: Sender<notify::Result<notify::Event>>| {
            let (on_change, filter, resolved) =
                (on_change.clone(), filter.clone(), resolved.clone());
            move |event: notify::Result<notify::Event>| {
                // An error's paths too: which watched folder it names decides whether it is one.
                let event = event
                    .map(|mut event| {
                        for path in &mut event.paths {
                            resolved.as_watched(path);
                        }
                        event
                    })
                    .map_err(|mut error| {
                        for path in &mut error.paths {
                            resolved.as_watched(path);
                        }
                        error
                    });
                // Only for a file reported, or an error: a change to anything
                // else would wake the consumer for nothing.
                let is_reported = event.as_ref().map_or(true, |event| {
                    event.paths.iter().any(|path| filter.matches(path))
                });
                // Fails only once the `Watcher` is dropped: nobody is left
                // to tell.
                let _ = sender.send(event);
                if is_reported && let Some(on_change) = on_change.get() {
                    on_change();
                }
            }
        };
        let mut native = native
            .then(|| {
                <RecommendedWatcher as notify::Watcher>::new(
                    handler(sender.clone()),
                    Config::default(),
                )
            })
            .transpose()?;
        let mut polling = <PollWatcher as notify::Watcher>::new(
            handler(sender.clone()),
            Config::default().with_manual_polling(),
        )?;

        for (path, mode) in folders {
            if let Some(native) = &mut native {
                notify::Watcher::watch(native, &path, mode)?;
            }
            notify::Watcher::watch(&mut polling, &path, mode)?;
            // Force triggering an initial "Added" event for all files. The
            // receiver is still here, so the sends cannot fail.
            let depth = match mode {
                RecursiveMode::Recursive => usize::MAX,
                RecursiveMode::NonRecursive => 1,
            };
            for entry in WalkDir::new(&path).max_depth(depth) {
                let event = match entry {
                    Ok(entry) => Ok(notify::Event::new(notify::EventKind::Create(
                        notify::event::CreateKind::File,
                    ))
                    .add_path(entry.path().into())),
                    Err(error) => Err(walk_error(error)),
                };
                let _ = sender.send(event);
            }
        }

        Ok(Watcher {
            _native: native,
            polling,
            queue: Mutex::new(Queue {
                receiver,
                reported: Reported::default(),
            }),
            filter,
            on_change,
            folders: folder_paths,
        })
    }

    /// Called, on the watcher's own thread, whenever a change is reported -
    /// how a consumer learns there is something to `take_events`. Set once;
    /// a second callback is ignored.
    pub fn set_on_change(&self, callback: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(callback));
    }

    /// Scans the watched folders for what the native watcher missed; the
    /// safety net, run every few seconds. notify reports a file whose size or
    /// modification time changed since the last scan: a save that keeps both
    /// is missed.
    pub fn poll(&self) -> notify::Result<()> {
        self.polling.poll()
    }

    /// Drains the events reported so far, one per path, for the files the
    /// watcher reports - by extension, or the set it watches: each path's
    /// state as the file
    /// system has it now, leaving out what was already reported. Also what
    /// went wrong since the last drain: a file the walk couldn't read, an
    /// error the OS watcher reported.
    pub fn take_events(&self) -> (Vec<(PathBuf, Event)>, Vec<Error>) {
        let mut queue = crate::lock(&self.queue);
        let mut events: Vec<(PathBuf, Event)> = Vec::new();
        let mut errors = Vec::new();
        for event_result in queue.receiver.try_iter() {
            let event = match event_result {
                Ok(event) => event,
                Err(error) => {
                    if !is_an_entry_gone_mid_scan(&error, &self.folders) {
                        errors.push(Error::from(error));
                    }
                    continue;
                }
            };
            let kind = match event.kind {
                notify::EventKind::Create(_) => Event::Added,
                notify::EventKind::Modify(_) => Event::Changed,
                notify::EventKind::Remove(_) => Event::Removed,
                notify::EventKind::Any
                | notify::EventKind::Access(_)
                | notify::EventKind::Other => continue,
            };
            // Every path: a rename names both ends.
            for path in &event.paths {
                if !self.filter.matches(path) {
                    continue;
                }
                match events.iter_mut().find(|(known, _)| known == path) {
                    Some((_, known)) => *known = kind,
                    None => events.push((path.clone(), kind)),
                }
            }
        }
        let reported = &mut queue.reported;
        let events = events
            .into_iter()
            .filter_map(|(path, kind)| {
                let observed = Observed::of(&path);
                reported
                    .report(&path, kind, observed)
                    .map(|kind| (path, kind))
            })
            .collect();
        (events, errors)
    }
}

/// The watched folders whose path goes through a symbolic link, each with the path the OS
/// resolves it to: a native watcher reports the resolved paths (macOS's FSEvents reports
/// `/private/var/..` for a folder watched as `/var/..`), which neither the filter nor the
/// caller would recognize.
// TODO(Library) notify 9 says its events keep the path a folder was watched by: on macOS, check
// FSEvents does, and delete this if so.
struct ResolvedFolders(Vec<(PathBuf, PathBuf)>);

impl ResolvedFolders {
    fn of<'a>(folders: impl IntoIterator<Item = &'a PathBuf>) -> Self {
        Self(
            folders
                .into_iter()
                .filter_map(|folder| {
                    let resolved = std::fs::canonicalize(folder).ok()?;
                    (resolved != *folder).then(|| (resolved, folder.clone()))
                })
                .collect(),
        )
    }

    /// `path` under the folder as it is watched, where it is under the path that folder
    /// resolves to.
    fn as_watched(&self, path: &mut PathBuf) {
        for (resolved, watched) in &self.0 {
            if let Ok(relative) = path.strip_prefix(resolved) {
                *path = watched.join(relative);
                return;
            }
        }
    }
}

/// A file or subfolder deleted between a scan listing it and reading it: the
/// poll's scan and the first walk race every temporary file written beside
/// what they watch (a `write_atomically`'s). Not a failure: a file already
/// reported has its removal reported as an event. A watched folder gone is one.
fn is_an_entry_gone_mid_scan(error: &notify::Error, folders: &[PathBuf]) -> bool {
    let is_not_found = match &error.kind {
        notify::ErrorKind::Io(io_error) => io_error.kind() == std::io::ErrorKind::NotFound,
        notify::ErrorKind::PathNotFound => true,
        _ => false,
    };
    is_not_found
        && !error.paths.is_empty()
        && !error.paths.iter().any(|path| folders.contains(path))
}

/// A folder entry the walk couldn't read, as the watcher's own errors are.
fn walk_error(error: walkdir::Error) -> notify::Error {
    let path = error.path().map(Path::to_owned);
    let notify_error = match error.into_io_error() {
        Some(io_error) => notify::Error::io(io_error),
        // A symbolic link loop: the only walk error that is not the OS's.
        None => notify::Error::generic("a symbolic link loops back on itself"),
    };
    match path {
        Some(path) => notify_error.add_path(path),
        None => notify_error,
    }
}

struct Queue {
    receiver: Receiver<notify::Result<notify::Event>>,
    reported: Reported,
}

/// What identifies a version of a file without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
}

/// A file as the file system has it right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Observed {
    Present(Stamp),
    Gone,
    /// There, but its metadata cannot be read: whatever reads the file next
    /// will find out why.
    Unreadable,
}

impl Observed {
    fn of(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(metadata) => match metadata.modified() {
                Ok(modified) => Observed::Present(Stamp {
                    modified,
                    len: metadata.len(),
                }),
                Err(_) => Observed::Unreadable,
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Observed::Gone,
            Err(_) => Observed::Unreadable,
        }
    }
}

/// The last state reported for each file.
#[derive(Default)]
struct Reported(HashMap<PathBuf, ReportedState>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReportedState {
    Present(Stamp),
    Removed,
}

impl Reported {
    /// What to report about `path`, given what an event said (`kind`) and
    /// what the file system says (`observed`); `None` when nothing changed
    /// since the last report. Records what it reports.
    fn report(&mut self, path: &Path, kind: Event, observed: Observed) -> Option<Event> {
        match observed {
            Observed::Present(stamp) => {
                let state = ReportedState::Present(stamp);
                let previous = self.0.insert(path.to_owned(), state);
                (previous != Some(state)).then_some(match kind {
                    // Gone and back within one drain.
                    Event::Removed => Event::Added,
                    Event::Added | Event::Changed => kind,
                })
            }
            Observed::Gone => match self.0.insert(path.to_owned(), ReportedState::Removed) {
                Some(ReportedState::Present(_)) => Some(Event::Removed),
                // Already reported gone, or never reported at all (a file
                // created and deleted between two drains).
                Some(ReportedState::Removed) | None => None,
            },
            Observed::Unreadable => {
                self.0.remove(path);
                Some(kind)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn present(seconds: u64, len: u64) -> Observed {
        Observed::Present(Stamp {
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
            len,
        })
    }

    /// The native watcher and the poll both report one edit.
    #[test]
    fn a_change_seen_by_both_watchers_is_reported_once() {
        let mut reported = Reported::default();
        let path = Path::new("a.fs");
        let mut report = |kind, observed| reported.report(path, kind, observed);
        assert_eq!(report(Event::Added, present(1, 10)), Some(Event::Added));
        assert_eq!(report(Event::Changed, present(2, 10)), Some(Event::Changed));
        assert_eq!(report(Event::Changed, present(2, 10)), None);
        assert_eq!(report(Event::Changed, present(2, 11)), Some(Event::Changed));
        assert_eq!(report(Event::Removed, Observed::Gone), Some(Event::Removed));
        assert_eq!(report(Event::Removed, Observed::Gone), None);
        assert_eq!(report(Event::Added, present(2, 11)), Some(Event::Added));
    }

    /// A rename reports its old name as modified; the file is gone.
    #[test]
    fn a_file_that_is_gone_is_removed_whatever_the_event_said() {
        let mut reported = Reported::default();
        let path = Path::new("a.fs");
        reported.report(path, Event::Added, present(1, 10));
        assert_eq!(
            reported.report(path, Event::Changed, Observed::Gone),
            Some(Event::Removed)
        );
        // Never reported, so nothing to take back.
        assert_eq!(
            reported.report(Path::new("b.fs"), Event::Changed, Observed::Gone),
            None
        );
    }

    #[test]
    fn an_entry_gone_mid_scan_is_no_error_but_a_watched_folder_gone_is() {
        let folders = [PathBuf::from("watched")];
        let gone = |path: &str| {
            notify::Error::io(std::io::ErrorKind::NotFound.into()).add_path(path.into())
        };
        assert!(is_an_entry_gone_mid_scan(&gone("watched/.tmp1"), &folders));
        assert!(!is_an_entry_gone_mid_scan(&gone("watched"), &folders));
        let denied = notify::Error::io(std::io::ErrorKind::PermissionDenied.into())
            .add_path("watched/sub".into());
        assert!(!is_an_entry_gone_mid_scan(&denied, &folders));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_always_reported() {
        let mut reported = Reported::default();
        let path = Path::new("a.fs");
        for _ in 0..2 {
            assert_eq!(
                reported.report(path, Event::Changed, Observed::Unreadable),
                Some(Event::Changed)
            );
        }
    }

    // Real files in a temporary folder, through the real watchers. Each wait
    // fails by timeout rather than hanging; a native watcher reports within
    // milliseconds, but a loaded CI machine can take much longer.

    const PATIENCE: Duration = Duration::from_secs(10);
    /// How long to listen for an event that must not come.
    const QUIET: Duration = Duration::from_millis(500);

    struct Folder {
        directory: tempfile::TempDir,
    }

    impl Folder {
        /// A folder holding `a.fs` and a file of another extension.
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            std::fs::write(directory.path().join("a.fs"), "first").unwrap();
            std::fs::write(directory.path().join("ignored.txt"), "first").unwrap();
            Self { directory }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.directory.path().join(name)
        }

        /// A watcher of the folder, past its initial batch.
        fn watch(&self, native: bool) -> Watcher {
            let filter = Filter::Extensions {
                extensions: vec!["fs".into()],
                excluded: Vec::new(),
            };
            let folders = vec![(self.directory.path().to_owned(), RecursiveMode::Recursive)];
            let watcher = Watcher::watching(folders, filter, native).unwrap();
            let (events, errors) = watcher.take_events();
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(events, [(self.path("a.fs"), Event::Added)]);
            watcher
        }
    }

    /// Drains until something is reported for each of `paths`, failing
    /// after `PATIENCE`; returns everything drained. Which of `Added` and
    /// `Changed` a native watcher reports for an edit is the platform's call
    /// (macOS merges flags), so a test asserts the path, and `Removed` only
    /// when it means it.
    fn wait_for(watcher: &Watcher, paths: &[PathBuf]) -> Vec<(PathBuf, Event)> {
        let started = Instant::now();
        let mut drained: Vec<(PathBuf, Event)> = Vec::new();
        while !paths
            .iter()
            .all(|path| drained.iter().any(|(reported, _)| reported == path))
        {
            assert!(
                started.elapsed() < PATIENCE,
                "nothing was reported for one of {paths:?}; got {drained:?}"
            );
            let (events, errors) = watcher.take_events();
            assert!(errors.is_empty(), "{errors:?}");
            drained.extend(events);
            std::thread::sleep(Duration::from_millis(10));
        }
        drained
    }

    /// One report for `path`, telling the file is there.
    fn reported_present_once(drained: &[(PathBuf, Event)], path: &Path) -> bool {
        let reports: Vec<Event> = drained
            .iter()
            .filter(|(reported, _)| reported == path)
            .map(|(_, event)| *event)
            .collect();
        matches!(reports.as_slice(), [Event::Added | Event::Changed])
    }

    /// What is reported over `QUIET`, after a poll.
    fn reported_after_a_poll(watcher: &Watcher) -> Vec<(PathBuf, Event)> {
        watcher.poll().unwrap();
        std::thread::sleep(QUIET);
        let (events, errors) = watcher.take_events();
        assert!(errors.is_empty(), "{errors:?}");
        events
    }

    /// The poll reports a file whose size or modification time changed: set
    /// the time rather than rely on the clock moving between two writes.
    fn write_later(path: &Path, content: &str) {
        let modified = std::fs::metadata(path).unwrap().modified().unwrap();
        std::fs::write(path, content).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified + Duration::from_secs(2))
            .unwrap();
    }

    #[test]
    fn an_edit_both_watchers_see_is_reported_once() {
        let folder = Folder::new();
        let watcher = folder.watch(true);
        write_later(&folder.path("a.fs"), "second");
        let drained = wait_for(&watcher, &[folder.path("a.fs")]);
        assert!(
            reported_present_once(&drained, &folder.path("a.fs")),
            "{drained:?}"
        );
        assert_eq!(reported_after_a_poll(&watcher), []);
    }

    /// What a network drive gets: no native events at all.
    #[test]
    fn the_poll_alone_reports_an_edit_an_addition_and_a_removal() {
        let folder = Folder::new();
        let watcher = folder.watch(false);
        write_later(&folder.path("a.fs"), "second");
        std::fs::write(folder.path("b.fs"), "new").unwrap();
        std::fs::write(folder.path("ignored.txt"), "second").unwrap();
        let mut reported = reported_after_a_poll(&watcher);
        reported.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(
            reported,
            [
                (folder.path("a.fs"), Event::Changed),
                (folder.path("b.fs"), Event::Added),
            ]
        );
        std::fs::remove_file(folder.path("a.fs")).unwrap();
        assert_eq!(
            reported_after_a_poll(&watcher),
            [(folder.path("a.fs"), Event::Removed)]
        );
        assert_eq!(reported_after_a_poll(&watcher), []);
    }

    /// How editors save, and how `write_atomically` does: a temporary file
    /// renamed over the target.
    #[test]
    fn an_atomic_save_is_reported_once() {
        let folder = Folder::new();
        let watcher = folder.watch(true);
        crate::write_atomically(&folder.path("a.fs"), b"second, longer").unwrap();
        let drained = wait_for(&watcher, &[folder.path("a.fs")]);
        assert!(
            reported_present_once(&drained, &folder.path("a.fs")),
            "{drained:?}"
        );
        assert_eq!(reported_after_a_poll(&watcher), []);
    }

    #[test]
    fn a_renamed_file_is_removed_under_its_old_name_and_added_under_its_new_one() {
        let folder = Folder::new();
        let watcher = folder.watch(true);
        std::fs::rename(folder.path("a.fs"), folder.path("b.fs")).unwrap();
        let drained = wait_for(&watcher, &[folder.path("a.fs"), folder.path("b.fs")]);
        let old_name: Vec<&(PathBuf, Event)> = drained
            .iter()
            .filter(|(path, _)| *path == folder.path("a.fs"))
            .collect();
        assert_eq!(old_name, [&(folder.path("a.fs"), Event::Removed)]);
        assert!(
            reported_present_once(&drained, &folder.path("b.fs")),
            "{drained:?}"
        );
        assert_eq!(reported_after_a_poll(&watcher), []);
    }

    /// A file watched alone: its neighbours are not reported, whatever their
    /// extension.
    #[test]
    fn a_watched_file_is_reported_and_its_neighbours_are_not() {
        let folder = Folder::new();
        std::fs::write(folder.path("b.fs"), "first").unwrap();
        let watcher = Watcher::files_with_native_watcher([folder.path("a.fs")], false).unwrap();
        assert_eq!(
            watcher.take_events().0,
            [(folder.path("a.fs"), Event::Added)]
        );
        write_later(&folder.path("a.fs"), "second");
        write_later(&folder.path("b.fs"), "second");
        assert_eq!(
            reported_after_a_poll(&watcher),
            [(folder.path("a.fs"), Event::Changed)]
        );
    }

    #[test]
    fn a_removal_is_reported_once() {
        let folder = Folder::new();
        let watcher = folder.watch(true);
        std::fs::remove_file(folder.path("a.fs")).unwrap();
        let drained = wait_for(&watcher, &[folder.path("a.fs")]);
        assert_eq!(drained, [(folder.path("a.fs"), Event::Removed)]);
        assert_eq!(reported_after_a_poll(&watcher), []);
    }

    /// What the owner writes itself, under an excluded folder, is never
    /// reported and never wakes it: only another's file does.
    #[test]
    fn a_file_under_an_excluded_folder_neither_reports_nor_wakes() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let folder = Folder::new();
        let own = folder.path("own");
        std::fs::create_dir(&own).unwrap();
        let watcher =
            Watcher::new_excluding([folder.directory.path()], ["fs"], [own.clone()]).unwrap();
        let woken = Arc::new(AtomicBool::new(false));
        watcher.set_on_change({
            let woken = woken.clone();
            move || woken.store(true, Ordering::SeqCst)
        });
        let (events, _) = watcher.take_events();
        assert_eq!(events, [(folder.path("a.fs"), Event::Added)]);

        std::fs::write(own.join("b.fs"), "mine").unwrap();
        assert_eq!(reported_after_a_poll(&watcher), []);
        assert!(!woken.load(Ordering::SeqCst));

        std::fs::write(folder.path("c.fs"), "theirs").unwrap();
        wait_for(&watcher, &[folder.path("c.fs")]);
        assert!(woken.load(Ordering::SeqCst));
    }

    /// A folder watched through a symbolic link reports its files under the link, as it
    /// was asked for, whatever path the OS resolves it to.
    #[cfg(unix)]
    #[test]
    fn a_folder_watched_through_a_link_reports_its_files_under_the_link() {
        let folder = Folder::new();
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("link");
        std::os::unix::fs::symlink(folder.directory.path(), &link).unwrap();
        let watcher = Watcher::new([&link], ["fs"]).unwrap();
        let (events, _) = watcher.take_events();
        assert_eq!(events, [(link.join("a.fs"), Event::Added)]);

        std::fs::write(folder.path("b.fs"), "new").unwrap();
        wait_for(&watcher, &[link.join("b.fs")]);
    }
}
