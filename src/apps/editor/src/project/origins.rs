//! Keeping an eye on the files the project's scenes came from, and on the
//! files its assets are, watched as the library's are (`watching`): what
//! changed is an update - taken at once when the file's own text changed,
//! offered otherwise - and what is gone is a file to relink, or to copy in
//! again. Library entries are the library watcher's; these are the user's
//! own files - whose versions include those of the library's modules they
//! import, so a module edit is an update of theirs too, with no file read,
//! hot reloaded as a library entry's (`314-Library Hot Reload.md`).
//! See `208-Project Assets.md` and `312-Project Copy Dependencies.md`.

use crate::document::{AssetFile, AssetId, Document, FileContent, NewVersion, Origin, SceneId};
use crate::editor_state::EditorState;
use coollab_scenes::{CopySource, SceneLibrary, VersionsBefore};
use scene_format::FileFormat;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, SystemTime};
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, OptionExt, Result, foldwatch, internal_error};

/// Where the scenes' origins stand: which hold a newer version, and which
/// files the project misses.
#[derive(Default)]
pub struct Origins {
    /// Every scene whose origin - the library, or the user's file - holds a
    /// version other than its own, with that version's origin: an update,
    /// whose version is built when it is taken ([`Self::new_version`]).
    pub updates: BTreeMap<SceneId, Origin>,
    /// The assets whose file is nowhere: a stored one gone from `assets` and
    /// from where it is copied from, a linked one moved or deleted.
    pub missing: BTreeSet<AssetId>,
    /// The origin files that cannot be read, with why: the updates of the
    /// scenes that came from them are not offered.
    pub unreadable: BTreeMap<PathBuf, Error>,
    /// What each user's file scenes came from held when last read: an update
    /// of every scene from it whose version is not its own, its imports
    /// resolving to the library's modules - once the file or one of those
    /// modules changed, or for a scene from it made since (a split, a paste).
    files: BTreeMap<PathBuf, FileContent>,
    /// When each origin file was read last, and how big it was then: one the
    /// watcher reports again unchanged - every file, when it starts watching
    /// anew - is not read again.
    read: BTreeMap<PathBuf, Stamp>,
    /// The files the runtime read with no content hash (a linked asset, a
    /// path a stored value gives), as they were when last looked at: one whose
    /// stamp moved since is said changed to the runtime, which reads it
    /// again (`246-File Versions.md`).
    followed: BTreeMap<PathBuf, LastSeen>,
    /// The document's and the library's revisions `updates` was computed
    /// at; `None` once a check changed `files`.
    computed_at: Option<(u64, u64)>,
    /// Whether a check of the user's files was taken: until then, `missing`
    /// says nothing.
    has_checked: bool,
}

impl Origins {
    /// Computes `updates` again when the document, the library or the files
    /// changed since. Whether it did.
    pub fn refresh(&mut self, document: &Document, library: &SceneLibrary) -> bool {
        let now = (document.revision(), library.revision());
        if self.computed_at == Some(now) {
            return false;
        }
        self.computed_at = Some(now);
        // Of each file, once, however many scenes came from it.
        let mut file_origins: BTreeMap<&Path, Origin> = BTreeMap::new();
        let mut updates = BTreeMap::new();
        for (id, scene) in document.copies_and_tables() {
            if let Some(update) = document.library_update(id, library) {
                updates.insert(id, update);
                continue;
            }
            let Some((origin, path)) = scene
                .origin()
                .and_then(|origin| Some((origin, origin.file()?)))
            else {
                continue;
            };
            let Some(content) = self.files.get(path) else {
                continue;
            };
            let update = (file_origins.entry(path)).or_insert_with(|| content.origin_in(library));
            if update != origin {
                updates.insert(id, update.clone());
            }
        }
        self.updates = updates;
        true
    }

    /// The version `update`, an origin of [`Self::updates`], brings: the library entry's, or
    /// the file's as last read, its imports resolving to `library`'s modules.
    pub fn new_version(&self, update: &Origin, library: &SceneLibrary) -> Result<NewVersion> {
        let version = match update {
            Origin::Library { entry, .. } => library
                .find(entry)
                .map(NewVersion::of_entry)
                .with_internal_context(|| format!("updating to {entry}, which the library lost"))?,
            Origin::File { path, .. } => (self.files.get(path))
                .with_internal_context(|| {
                    format!("updating to '{}', which was never read", path.display())
                })?
                .version_in(library),
        };
        if version.origin != *update {
            return Err(internal_error!(
                "updating to a version of {update:?} the library or the file no longer holds"
            ));
        }
        Ok(version)
    }

    /// Whether `held`, the origin of one of the project's copies, was current just before the
    /// library batch that moved `before`'s versions: its entry's version then, or its file's as
    /// last read, its imports resolving to the modules then.
    pub fn was_current(
        &self,
        held: &Origin,
        before: &VersionsBefore,
        library: &SceneLibrary,
    ) -> bool {
        match held {
            Origin::Library {
                entry,
                version_hash,
            } => before.entry_version(entry, library) == Some(*version_hash),
            Origin::File { path, .. } => (self.files.get(path))
                .is_some_and(|content| content.origin_before(before, library) == *held),
        }
    }

    pub fn has_checked(&self) -> bool {
        self.has_checked
    }

    /// Takes what a check of the user's files found. Returns the stored
    /// assets whose file is gone and can be copied in again, and the files
    /// the runtime reads with no content hash that changed.
    pub fn checked(&mut self, found: Found) -> (Vec<AssetId>, Vec<PathBuf>) {
        let Found {
            read,
            mut stamps,
            unreadable,
            missing,
            lost,
            mut followed,
            files_changed,
        } = found;
        self.followed.append(&mut followed);
        self.files.extend(read);
        for (path, error) in unreadable {
            match error {
                Some(error) => self.unreadable.insert(path, error),
                None => self.unreadable.remove(&path),
            };
        }
        self.read.append(&mut stamps);
        self.missing = missing;
        self.computed_at = None;
        self.has_checked = true;
        (lost, files_changed)
    }
}

/// A file found for an asset, and what it holds.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FoundFile {
    pub asset: AssetId,
    pub path: PathBuf,
    /// Stable across runs and machines (`utils::StableHasher`): two files with
    /// the same bytes share it, whatever their path.
    #[serde(with = "utils::hash_as_string")]
    #[schemars(with = "String")]
    pub content_hash: u64,
}

/// The files of the project at `folder` to watch: those its scenes came from,
/// those its assets are, and those the runtime `read` with no content hash -
/// a path a stored value gives.
pub fn files_to_watch(
    document: &Document,
    folder: &Path,
    read: &[(PathBuf, SystemTime)],
) -> BTreeSet<PathBuf> {
    let origins = document
        .copies_and_tables()
        // A library entry's is the library watcher's.
        .filter_map(|(_, scene)| Some(scene.origin()?.file()?.to_owned()));
    let assets = document
        .assets()
        .iter()
        .map(|(id, asset)| folder.join(asset.path(*id)));
    let read = read.iter().map(|(path, _)| path.clone());
    origins.chain(assets).chain(read).collect()
}

/// What a check of the files that changed looks at, gathered from the
/// document on the UI thread.
pub struct Check {
    /// The origin files of scenes that changed.
    origins: Vec<Watched>,
    /// Every asset: whether its file is there is checked each time, a stat
    /// apiece.
    assets: Vec<WatchedAsset>,
    /// The files the runtime read with no content hash that the watcher
    /// reported.
    followed: Vec<Followed>,
}

/// A file the runtime read with no content hash.
struct Followed {
    path: PathBuf,
    last: LastSeen,
    /// When the runtime last read it.
    read_at: SystemTime,
}

/// How a followed file was when last looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LastSeen {
    Never,
    Absent,
    At(Stamp),
}

/// A user's file a scene came from.
struct Watched {
    path: PathBuf,
    /// When it was read last.
    read: Option<Stamp>,
}

struct WatchedAsset {
    id: AssetId,
    /// Where the project reads it.
    path: PathBuf,
    comes_back: ComesBack,
}

/// How an asset's file comes back if it goes.
enum ComesBack {
    /// A stored one is copied in again from there.
    CopyFrom(PathBuf),
    Nowhere,
}

/// What the files of the project in `folder` are, for a check of those of
/// `changed`, the runtime having `read` some with no content hash.
pub fn gather(
    document: &Document,
    origins: &Origins,
    folder: &Path,
    read: &[(PathBuf, SystemTime)],
    changed: &BTreeSet<PathBuf>,
) -> Check {
    let origin_files: BTreeSet<&Path> = document
        .copies_and_tables()
        .filter_map(|(_, scene)| scene.origin()?.file())
        .filter(|path| changed.contains(*path))
        .collect();
    let watched_origins = (origin_files.into_iter())
        .map(|path| Watched {
            path: path.to_owned(),
            read: origins.read.get(path).copied(),
        })
        .collect();
    let assets = document
        .assets()
        .iter()
        .map(|(id, asset)| WatchedAsset {
            id: *id,
            path: folder.join(asset.path(*id)),
            comes_back: match (&asset.file, &asset.copy_from) {
                (AssetFile::Stored { .. } | AssetFile::Linked { .. }, Some(copy_from)) => {
                    ComesBack::CopyFrom(copy_from.clone())
                }
                (AssetFile::Stored { .. } | AssetFile::Linked { .. }, None) => ComesBack::Nowhere,
            },
        })
        .collect();
    let followed = read
        .iter()
        .filter(|(path, _)| changed.contains(path))
        .map(|(path, read_at)| Followed {
            last: origins
                .followed
                .get(path)
                .copied()
                .unwrap_or(LastSeen::Never),
            path: path.clone(),
            read_at: *read_at,
        })
        .collect();
    Check {
        origins: watched_origins,
        assets,
        followed,
    }
}

/// What a check found.
pub struct Found {
    /// What each origin file read holds.
    read: BTreeMap<PathBuf, FileContent>,
    /// The origin files read, by when.
    stamps: BTreeMap<PathBuf, Stamp>,
    /// Why each origin file looked at could not be read, `None` when it
    /// could, or is gone.
    unreadable: BTreeMap<PathBuf, Option<Error>>,
    /// The assets whose file is nowhere.
    missing: BTreeSet<AssetId>,
    /// The stored assets whose file is gone, which can be copied in - or for
    /// an authored one, written - again.
    lost: Vec<AssetId>,
    /// The followed files looked at, as they are now.
    followed: BTreeMap<PathBuf, LastSeen>,
    /// Those of them that changed since last looked at: the runtime reads
    /// them again.
    files_changed: Vec<PathBuf>,
}

/// When a file was last changed, and how big: reading it again is only worth
/// it when one of the two moved.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// What the files hold now.
fn check(check: Check) -> Found {
    let mut found = Found {
        read: BTreeMap::new(),
        stamps: BTreeMap::new(),
        unreadable: BTreeMap::new(),
        missing: BTreeSet::new(),
        lost: Vec::new(),
        followed: BTreeMap::new(),
        files_changed: Vec::new(),
    };
    for watched in check.origins {
        let Some(now) = stamp(&watched.path) else {
            // Gone: nothing to update to; the scenes keep working.
            found.unreadable.insert(watched.path, None);
            continue;
        };
        if watched.read == Some(now) {
            continue;
        }
        let outcome = read(&watched);
        found
            .unreadable
            .insert(watched.path.clone(), outcome.as_ref().err().cloned());
        // Gone, or mid-save, say: read again on the next change.
        let Ok(Some(content)) = outcome else {
            continue;
        };
        found.stamps.insert(watched.path.clone(), now);
        found.read.insert(watched.path, content);
    }
    for Followed {
        path,
        last,
        read_at,
    } in check.followed
    {
        let now = stamp(&path);
        let has_changed = match last {
            // Looked at for the first time: changed if saved since the
            // runtime read it.
            LastSeen::Never => now.is_some_and(|(modified, _)| modified > read_at),
            LastSeen::Absent => now.is_some(),
            LastSeen::At(stamp) => now != Some(stamp),
        };
        if has_changed {
            found.files_changed.push(path.clone());
        }
        found
            .followed
            .insert(path, now.map_or(LastSeen::Absent, LastSeen::At));
    }
    for asset in check.assets {
        if asset.path.is_file() {
            continue;
        }
        let comes_back = match asset.comes_back {
            ComesBack::CopyFrom(copy_from) => copy_from.is_file(),
            ComesBack::Nowhere => false,
        };
        if comes_back {
            found.lost.push(asset.id);
        } else {
            found.missing.insert(asset.id);
        }
    }
    found
}

/// What the file holds, read; `None` when it is gone.
fn read(watched: &Watched) -> Result<Option<FileContent>> {
    let path = &watched.path;
    let source = match CopySource::read(path) {
        Ok(source) => source,
        Err(_) if !path.exists() => return Ok(None),
        Err(error) => {
            return Err(error.context(format!(
                "'{}', which a scene came from, cannot be read: its updates are not offered",
                utils::display_filename(path)
            )));
        }
    };
    FileContent::read(path.clone(), source).map(Some)
}

/// Builds the watcher of the project's files - on the Blocking lane, since
/// it lists their folders - and hands it to the editor.
#[derive(Debug)]
pub struct StartWatchingProjectFiles {
    pub files: BTreeSet<PathBuf>,
}

impl Task for StartWatchingProjectFiles {
    type Output = ();

    fn name(&self) -> String {
        "Start watching the project's files".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It notices the files the project uses changing: cancelled, their updates would not be offered".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let files = self.files;
        let watched = task
            .blocking({
                let files = files.clone();
                move || foldwatch::Watcher::files(files)
            })
            .await?;
        task.main(move |editor: &mut EditorState| match watched {
            Ok(watcher) => editor.watch_project_files(files, watcher),
            Err(error) => editor.errors.report(
                Error::from(error)
                    .context("the project's files could not be watched")
                    .fix("changes to them will not be noticed: reopen the project to try again"),
                None,
            ),
        })
        .await
    }
}

/// Checks the project's files the watcher reported changed: spawned once
/// their changes have settled (`watching`).
pub struct CheckProjectFiles {
    pub watcher: Weak<foldwatch::Watcher>,
}

impl std::fmt::Debug for CheckProjectFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CheckProjectFiles")
    }
}

impl Task for CheckProjectFiles {
    type Output = ();

    fn name(&self) -> String {
        "Check the project's files".to_owned()
    }

    fn family(&self) -> Family {
        Family::Visible
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    /// The trigger's `max_delay` is the deadline.
    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Refused {
            why: "It reads the project's files that just changed: cancelled, those changes would not show until the next one".to_owned(),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        // Replaced by a watcher of other files: nothing left to check.
        let Some(watcher) = self.watcher.upgrade() else {
            return Ok(());
        };
        let (events, errors) = task.blocking(move || watcher.take_events()).await?;
        let changed: BTreeSet<PathBuf> = events.into_iter().map(|(path, _)| path).collect();
        let Some(gathered) = task
            .main(move |editor: &mut EditorState| editor.project_files_to_check(changed))
            .await?
        else {
            return Ok(());
        };
        let found = task.blocking(move || check(gathered)).await?;
        let watch_failure =
            Error::merged("some of the project's files could not be watched", errors)
                .map(|error| error.fix("changes to those files are not noticed"));
        task.main(move |editor: &mut EditorState| {
            editor.project_files_checked(found, watch_failure)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Whether a check finds `path` changed, last seen `last`, the runtime
    /// having read it at `read_at`; and how it is seen now.
    fn changed(path: &Path, last: LastSeen, read_at: SystemTime) -> (bool, LastSeen) {
        let found = check(Check {
            origins: Vec::new(),
            assets: Vec::new(),
            followed: vec![Followed {
                path: path.to_owned(),
                last,
                read_at,
            }],
        });
        (!found.files_changed.is_empty(), found.followed[path])
    }

    #[test]
    fn a_followed_file_changed_when_its_stamp_moved() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.png");
        std::fs::write(&path, b"a").unwrap();
        let now = stamp(&path).unwrap();
        let long_ago = SystemTime::UNIX_EPOCH;
        let later = now.0 + Duration::from_secs(60);

        // Looked at for the first time: changed only if saved after the read.
        assert_eq!(
            changed(&path, LastSeen::Never, later),
            (false, LastSeen::At(now))
        );
        assert!(changed(&path, LastSeen::Never, long_ago).0);
        // Seen before.
        assert!(!changed(&path, LastSeen::At(now), long_ago).0);
        let other = (now.0, now.1 + 1);
        assert!(changed(&path, LastSeen::At(other), long_ago).0);
        assert!(changed(&path, LastSeen::Absent, long_ago).0);
        // Gone since.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            changed(&path, LastSeen::At(now), long_ago),
            (true, LastSeen::Absent)
        );
    }
}
