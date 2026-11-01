//! Keeping an eye on the files the project's scenes came from, and on the
//! files its assets are: what changed is an update to offer - or to take at
//! once, for a scene that follows its origin - and what is gone is a file to
//! relink. Library entries are the library watcher's; these are the user's
//! own files. See `208-Project Assets.md`.

use crate::document::{AssetId, Document, Leaf, NewVersion, Origin, SceneId};
use crate::editor_state::EditorState;
use compiler_frontend::isf_source::{ImportedFile, IsfSource};
use compiler_frontend::scene_library::{DefinitionSource, SceneLibrary};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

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
    /// The part of `updates` the last check of the user's files found.
    file_updates: BTreeMap<SceneId, NewVersion>,
    /// The document's and the library's revisions `updates` was computed
    /// at; `None` once a check changed `file_updates`.
    computed_at: Option<(u64, u64)>,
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
            .leaf_scenes()
            .filter_map(|(id, _, _)| Some((id, document.library_update(id, library)?)))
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

    /// What a check of the user's files found.
    pub fn files_checked(
        &mut self,
        file_updates: BTreeMap<SceneId, NewVersion>,
        missing: BTreeSet<AssetId>,
    ) {
        self.file_updates = file_updates;
        self.missing = missing;
        self.computed_at = None;
    }
}

/// A file found for an asset, and what it holds.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FoundFile {
    pub asset: AssetId,
    pub path: PathBuf,
    /// Of its bytes.
    #[serde(with = "utils::hash_as_string")]
    #[schemars(with = "String")]
    pub content_hash: u64,
}

/// What one check looks at, gathered from the document on the UI thread.
pub struct Check {
    origins: Vec<(SceneId, Watched)>,
    /// Each asset's file, where the project reads it, and the file it is
    /// copied from, which brings it back if it goes.
    asset_files: Vec<(AssetId, PathBuf, Option<PathBuf>)>,
}

/// A user's file a scene came from, what kind of scene it made, and what it
/// held then.
struct Watched {
    path: PathBuf,
    is_isf: bool,
    content_hash: u64,
}

/// What the files of the project in `folder` are, for a check.
pub fn gather(document: &Document, folder: &Path) -> Check {
    let origins = document
        .leaf_scenes()
        .filter_map(|(id, scene, leaf)| {
            // From the library: the library watcher's.
            let Some(Origin::File { path, content_hash }) = scene.origin() else {
                return None;
            };
            let watched = Watched {
                path: path.clone(),
                is_isf: matches!(leaf, Leaf::Isf(_)),
                content_hash: *content_hash,
            };
            Some((id, watched))
        })
        .collect();
    let asset_files = document
        .assets()
        .iter()
        .map(|(id, asset)| (*id, folder.join(asset.path(*id)), asset.copy_from.clone()))
        .collect();
    Check {
        origins,
        asset_files,
    }
}

/// When a file was last seen changed, and how big: reading it again is only
/// worth it when one of the two moved.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// What a check found: the newer version of each scene whose file holds
/// one, and the assets whose file is nowhere.
type Found = (BTreeMap<SceneId, NewVersion>, BTreeSet<AssetId>);

/// What the files hold now; `seen` keeps each one's stamp and what it held
/// then, so an unchanged file is not read again. Also the linked files that
/// changed since the last check, which their nodes read again.
fn check(
    check: Check,
    seen: &mut BTreeMap<PathBuf, (Stamp, Option<NewVersion>)>,
) -> (Found, bool) {
    let mut updates = BTreeMap::new();
    for (scene, watched) in check.origins {
        let Some(now) = stamp(&watched.path) else {
            // Gone: nothing to update to; the scene keeps working.
            continue;
        };
        let version = match seen.get(&watched.path) {
            Some((stamp, version)) if *stamp == now => version.clone(),
            _ => {
                let version = read(&watched);
                seen.insert(watched.path.clone(), (now, version.clone()));
                version
            }
        };
        if let Some(version) = version
            && version.origin.content_hash() != watched.content_hash
        {
            updates.insert(scene, version);
        }
    }
    let mut missing = BTreeSet::new();
    let mut links_changed = false;
    for (asset, path, copy_from) in check.asset_files {
        match stamp(&path) {
            // Copied in again (`CopyAssetFiles`).
            None if copy_from.as_deref().is_some_and(Path::is_file) => {}
            None => {
                missing.insert(asset);
            }
            Some(now) => {
                let before = seen.insert(path, (now, None)).map(|(stamp, _)| stamp);
                links_changed |= before.is_some_and(|before| before != now);
            }
        }
    }
    ((updates, missing), links_changed)
}

/// What the file holds, read; `None` when it can't be - mid-save, say.
fn read(watched: &Watched) -> Option<NewVersion> {
    let path = &watched.path;
    let source = if watched.is_isf {
        DefinitionSource::Isf(IsfSource::read_file(path).ok()?)
    } else {
        DefinitionSource::Image(ImportedFile {
            path: path.clone(),
            content_hash: utils::hash_file(path).ok()??,
        })
    };
    Some(NewVersion::of_file(path.clone(), source))
}

/// Checks the files every second, for as long as the editor runs.
#[derive(Debug)]
pub struct WatchOrigins;

impl Task for WatchOrigins {
    type Output = ();

    fn name(&self) -> String {
        "Watch the project's files".to_owned()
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
        const INTERVAL: Duration = Duration::from_secs(1);
        let mut seen = BTreeMap::new();
        loop {
            let gathered = task
                .main(|editor: &mut EditorState| editor.origins_to_check())
                .await?;
            if let Some(gathered) = gathered {
                let (found, links_changed, kept) = task
                    .blocking(move || {
                        let (found, links_changed) = check(gathered, &mut seen);
                        (found, links_changed, seen)
                    })
                    .await?;
                seen = kept;
                task.main(move |editor: &mut EditorState| {
                    editor.origins_checked(found, links_changed)
                })
                .await?;
            }
            task.sleep(INTERVAL).await;
        }
    }
}
