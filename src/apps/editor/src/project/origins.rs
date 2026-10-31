//! Keeping an eye on the files the project's scenes came from, and on the
//! files its assets are: what changed is an update to offer - or to take at
//! once, for a scene that follows its origin - and what is gone is a file to
//! relink. Library entries are the library watcher's; these are the user's
//! own files. See `208-Project Assets.md`.

use crate::document::{AssetId, Document, Origin, SceneId};
use crate::editor_state::EditorState;
use compiler_frontend::isf_source::IsfSource;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// What the last check found.
#[derive(Default)]
pub struct Origins {
    /// What an update brings each scene whose file holds something else
    /// than it does.
    pub updates: BTreeMap<SceneId, OriginUpdate>,
    /// The assets whose file is nowhere: a stored one gone from `assets` and
    /// from where it came from, a linked one moved or deleted.
    pub missing: BTreeSet<AssetId>,
}

/// What a scene's file holds now.
#[derive(Clone, Debug)]
pub enum OriginUpdate {
    /// An ISF imported from a file, with what it reads.
    Isf(IsfSource),
    /// An image imported from a file: the bytes it holds now.
    Image { content_hash: u64 },
}

/// A file found for an asset, and what it holds.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FoundFile {
    pub asset: AssetId,
    pub path: PathBuf,
    /// Of its bytes.
    #[schemars(with = "String")]
    pub content_hash: u64,
    /// For a linked asset: `path` relative to the project's folder.
    pub relative: Option<PathBuf>,
}

/// What one check looks at, gathered from the document on the UI thread.
pub struct Check {
    origins: Vec<(SceneId, Watched)>,
    /// Each asset's file, where the project reads it, and the file it was
    /// copied from, which brings it back if it goes.
    asset_files: Vec<(AssetId, PathBuf, Option<PathBuf>)>,
}

enum Watched {
    Isf { path: PathBuf, content_hash: u64 },
    Image { path: PathBuf, content_hash: u64 },
}

/// What the files of the project in `folder` are, for a check.
pub fn gather(document: &Document, folder: &Path) -> Check {
    let mut origins = Vec::new();
    for (id, isf) in document.isfs() {
        if let Origin::File { path, content_hash } = &isf.origin {
            origins.push((
                id,
                Watched::Isf {
                    path: path.clone(),
                    content_hash: *content_hash,
                },
            ));
        }
    }
    for (id, image) in document.images() {
        // From the library: the library watcher's.
        if image.origin.is_some() {
            continue;
        }
        let Some(asset) = document.asset(image.asset) else {
            continue;
        };
        if let (Some(path), Some(content_hash)) = (&asset.origin, asset.content_hash) {
            origins.push((
                id,
                Watched::Image {
                    path: path.clone(),
                    content_hash,
                },
            ));
        }
    }
    let asset_files = document
        .assets()
        .iter()
        .map(|(id, asset)| (*id, folder.join(asset.path(*id)), asset.origin.clone()))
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

/// What the files hold now; `seen` keeps each one's stamp and what it held
/// then, so an unchanged file is not read again. Also the linked files that
/// changed since the last check, which their nodes read again.
fn check(
    check: Check,
    seen: &mut BTreeMap<PathBuf, (Stamp, Option<OriginUpdate>)>,
) -> (Origins, bool) {
    let mut origins = Origins::default();
    for (scene, watched) in check.origins {
        let (path, expected) = match &watched {
            Watched::Isf { path, content_hash } | Watched::Image { path, content_hash } => {
                (path.clone(), *content_hash)
            }
        };
        let Some(now) = stamp(&path) else {
            // Gone: nothing to update to; the scene keeps working.
            continue;
        };
        let update = match seen.get(&path) {
            Some((stamp, update)) if *stamp == now => update.clone(),
            _ => {
                let update = read(&watched, &path);
                seen.insert(path.clone(), (now, update.clone()));
                update
            }
        };
        let content_hash = match &update {
            Some(OriginUpdate::Isf(source)) => source.content_hash(),
            Some(OriginUpdate::Image { content_hash }) => *content_hash,
            None => continue,
        };
        if content_hash != expected
            && let Some(update) = update
        {
            origins.updates.insert(scene, update);
        }
    }
    let mut links_changed = false;
    for (asset, path, origin) in check.asset_files {
        match stamp(&path) {
            // Copied in again from where it came from (`CopyAssetFiles`).
            None if origin.as_deref().is_some_and(Path::is_file) => {}
            None => {
                origins.missing.insert(asset);
            }
            Some(now) => {
                let before = seen.insert(path, (now, None)).map(|(stamp, _)| stamp);
                links_changed |= before.is_some_and(|before| before != now);
            }
        }
    }
    (origins, links_changed)
}

/// What the file holds, read; `None` when it can't be - mid-save, say.
fn read(watched: &Watched, path: &Path) -> Option<OriginUpdate> {
    match watched {
        Watched::Isf { .. } => {
            let text = std::fs::read_to_string(path).ok()?;
            let name = path.file_name()?.to_string_lossy().into_owned();
            let source = IsfSource::read_beside(path.parent()?, &name, &text).ok()?;
            Some(OriginUpdate::Isf(source))
        }
        Watched::Image { .. } => {
            let bytes = std::fs::read(path).ok()?;
            Some(OriginUpdate::Image {
                content_hash: utils::stable_hash_of_bytes(&bytes),
            })
        }
    }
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
