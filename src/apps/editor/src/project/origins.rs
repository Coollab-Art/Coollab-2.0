//! Keeping an eye on the files the project's scenes came from, and on the
//! files its assets are, watched as the library's are (`watching`): what
//! changed is an update to offer - or to take at once, for a scene that
//! follows its origin - and what is gone is a file to relink, or to copy in
//! again. Library entries are the library watcher's; these are the user's
//! own files. See `208-Project Assets.md`.

use crate::document::{AssetFile, AssetId, Document, NewVersion, Origin, SceneId};
use crate::editor_state::EditorState;
use coollab_scenes::{FileSource, SceneLibrary};
use scene_format::SceneFormat;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, SystemTime};
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result, foldwatch};

/// Where the scenes' origins stand: which hold a newer version, and which
/// files the project misses.
#[derive(Default)]
pub struct Origins {
    /// Every scene whose origin - the library, or the user's file - holds a
    /// version other than its own, with that version: what an update brings.
    pub updates: BTreeMap<SceneId, NewVersion>,
    /// The assets whose file is nowhere: a stored one gone from `assets` and
    /// from where it is copied from, a linked one moved or deleted.
    pub missing: BTreeSet<AssetId>,
    /// The scenes whose origin file cannot be read, with why: their updates
    /// are not offered.
    pub unreadable: BTreeMap<SceneId, Error>,
    /// The part of `updates` the checks of the user's files found.
    file_updates: BTreeMap<SceneId, NewVersion>,
    /// When each origin file was read last, and how big it was then: one the
    /// watcher reports again unchanged - every file, when it starts watching
    /// anew - is not read again.
    read: BTreeMap<PathBuf, Stamp>,
    /// The files the runtime read with no content hash (a linked asset, a
    /// path a variable gives), as they were when last looked at: one whose
    /// stamp moved since is said changed to the runtime, which reads it
    /// again (`246-File Versions.md`).
    followed: BTreeMap<PathBuf, LastSeen>,
    /// The document's and the library's revisions `updates` was computed
    /// at; `None` once a check changed `file_updates`.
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
        self.updates = document
            .file_scenes()
            .filter_map(|(id, _)| Some((id, document.library_update(id, library)?)))
            .chain(
                self.file_updates
                    .iter()
                    .filter(|(id, version)| {
                        document
                            .scene(**id)
                            .and_then(|scene| scene.origin())
                            .is_some_and(|origin| *origin != version.origin)
                    })
                    .map(|(id, version)| (*id, version.clone())),
            )
            .collect();
        true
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
        for (scene, version) in read {
            match version {
                Some(version) => self.file_updates.insert(scene, version),
                None => self.file_updates.remove(&scene),
            };
        }
        for (scene, error) in unreadable {
            match error {
                Some(error) => self.unreadable.insert(scene, error),
                None => self.unreadable.remove(&scene),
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
/// a path a variable gives.
pub fn files_to_watch(
    document: &Document,
    folder: &Path,
    read: &[(PathBuf, SystemTime)],
) -> BTreeSet<PathBuf> {
    let origins = document
        .file_scenes()
        .filter_map(|(_, scene)| match scene.origin()? {
            Origin::File { path, .. } => Some(path.clone()),
            // The library watcher's.
            Origin::Library { .. } => None,
        });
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
    /// The scenes whose origin file changed.
    origins: Vec<(SceneId, Watched)>,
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

/// A user's file a scene came from, and what it held then.
struct Watched {
    path: PathBuf,
    version_hash: u64,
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
    /// The document holds its bytes: written again.
    Authored,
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
    let watched_origins = document
        .file_scenes()
        .filter_map(|(id, scene)| {
            let Some(Origin::File { path, version_hash }) = scene.origin() else {
                return None;
            };
            changed.contains(path).then(|| {
                let watched = Watched {
                    path: path.clone(),
                    version_hash: *version_hash,
                    read: origins.read.get(path).copied(),
                };
                (id, watched)
            })
        })
        .collect();
    let assets = document
        .assets()
        .iter()
        .map(|(id, asset)| WatchedAsset {
            id: *id,
            path: folder.join(asset.path(*id)),
            comes_back: match (&asset.file, &asset.copy_from) {
                (AssetFile::Authored { .. }, _) => ComesBack::Authored,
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
    /// The newer version of each scene whose file was read, `None` when it
    /// holds the scene's own.
    read: BTreeMap<SceneId, Option<NewVersion>>,
    /// The origin files read, by when.
    stamps: BTreeMap<PathBuf, Stamp>,
    /// Why each origin file looked at could not be read, `None` when it
    /// could, or is gone.
    unreadable: BTreeMap<SceneId, Option<Error>>,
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
    for (scene, watched) in check.origins {
        let Some(now) = stamp(&watched.path) else {
            // Gone: nothing to update to; the scene keeps working.
            found.unreadable.insert(scene, None);
            continue;
        };
        if watched.read == Some(now) {
            continue;
        }
        let outcome = read(&watched);
        found
            .unreadable
            .insert(scene, outcome.as_ref().err().cloned());
        // Gone, or mid-save, say: read again on the next change.
        let Ok(Some(version)) = outcome else {
            continue;
        };
        found.stamps.insert(watched.path, now);
        let is_newer = version.origin.version_hash() != watched.version_hash;
        found.read.insert(scene, is_newer.then_some(version));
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
            ComesBack::Authored => true,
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
fn read(watched: &Watched) -> Result<Option<NewVersion>> {
    let path = &watched.path;
    let source = match FileSource::read(path) {
        Ok(source) => source,
        Err(_) if !path.exists() => return Ok(None),
        Err(error) => {
            return Err(error.context(format!(
                "'{}', which a scene came from, cannot be read: its updates are not offered",
                utils::display_filename(path)
            )));
        }
    };
    Ok(Some(NewVersion::of_file(path.clone(), source)))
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
