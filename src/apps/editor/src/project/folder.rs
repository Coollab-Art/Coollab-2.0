//! What a project folder holds, read and written off the UI thread:
//!
//! - `project.coollab`, which says the folder is a project, written once;
//! - `.coollab/sync/<session>/<n>.segment`: each session's changes, one
//!   record per command (`persistence::append_record`), in a new file every
//!   30 seconds of editing - a sync client uploads a file only once it stops
//!   changing;
//! - `.coollab/sync/<session>/heartbeat-<n>.json5`: that the session is still
//!   there, and what it holds (`sessions`);
//! - `.coollab/snapshots/<session>-<frontier>.loro`: the whole document as
//!   one session found it, never overwritten;
//! - `assets/<id>.<extension>`: the files the project stores, which its
//!   assets name (`208-Project Assets.md`).
//!
//! [`ProjectFile`] is the one place these names are spelled. Opening merges
//! every snapshot and every record - merging is idempotent, so overlap is
//! harmless - then writes one snapshot of it all, a [`Consolidation`]: the
//! files it covers are deleted once every live session holds it, since a sync
//! client can carry a deletion before the file that replaces it. See
//! `207-Project Document and Sync.md`.

use super::sessions::{Heartbeat, read_heartbeat};
use crate::document::{ASSETS_FOLDER, session_name};
use crate::random::random_id;
use loro::{ExportMode, LoroDoc, VersionVector};
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

pub const MANIFEST: &str = "project.coollab";
const MANIFEST_MIGRATIONS: &[Migration] = &[];

/// The layout of the document this build reads and writes: bumped by a
/// change older builds would misread or refuse, a new variant included. A
/// project records the newest that read it (`upgrade_format`), which older builds refuse
/// rather than misread; this build reads every older one's shapes as they
/// are, never rewriting them (`guidelines/GENERAL.md`), but where a note below
/// says an older value is read otherwise.
/// - 2: a wire's `wire_reading` `NumberToDuration`.
/// - 3: a graph scene's image Input UiNode owns its stand-in, wired into its `default_function`
///   input, which an older Input lacks.
/// - 4: `SceneCopySource::Video`, a video file as a scene.
/// - 5: a `Duration` or a `TimePoint` value written in seconds, which an older build, reading
///   integer nanoseconds, refuses. An older project's nanoseconds are read as seconds.
/// - 6: a function type's parameters written as their ValueTypes alone (`["Position2D"]`), where
///   an older build requires each named (`{id, type}`): an image Input or Output UiNode's type.
/// - 7: `StoredKind::Expression`, a Math Expression UiNode: a variant an older build refuses.
/// - 8: `StoredKind::AudioLevels`, an Audio Levels UiNode: a variant an older build refuses.
/// - 9: no build wrote it.
/// - 10: a wire's `wire_reading` `NumberToAngle`.
/// - 11: the `audio` root map, the project's audio source. An older build - a format 10 one
///   included - reads past a root map it doesn't know, but takes the file it names for one
///   nothing uses, which its cleanup offers to remove, ticked by default.
/// - 12: a wire's conversion in two halves (`read_out`, `read_in`), which an older build reads
///   past, losing the choice. An older project's `wire_reading` is read into them.
/// - 13: the owner `wire` (`Owner::Held`), a UiNode a wire's bridge places: a variant an older
///   build refuses.
/// - 14: a UiNode feeding an input of its owner (a pick, a default function) nested in its
///   owner's map, under `owned`, with no wire: an older build would read it as missing. An older
///   project's owned UiNode, beside its owner with a wire into its input, is nested in its
///   owner's map as read (`store::nest_flat_owned`). Also the Switcher scene, of the scene kind
///   `switcher` - its columns, its layers and its clips - which an older build refuses to open,
///   naming the scene.
/// - 15: a particle scene's renderer, while it places none, under `renderer` in its scene's map,
///   and the steps of a wire's bridge under `bridge` in the wire's map, no UiNode of the canvas:
///   a format 14 build, reading past both, would place its own beside them and leave what the user
///   set on them unread. An older project's, UiNodes of the canvas owned by the scene or the wire,
///   are held off the canvas as read (`store::take_flat_held`).
/// - 16: a placement nested in an input stores no `output` but the one it was wired from, before
///   being collapsed or pasted into the input: its scene's interface says which output feeds the
///   input (`coollab_formats::output_feeding`). An older build, reading the output it stores as
///   the one feeding the input, would drop the placements storing none, and those storing one
///   their scene no longer has. An older project's `output`, stored on every nested placement, is
///   read as the one it was wired from, which counts only where several outputs fit the input:
///   an output a scene picked earlier had, never the new one's, is no longer read.
/// - 17: the inherited role `render_aspect_ratio`, which a graph's Render Aspect Ratio Input
///   UiNode reads: a variant an older build refuses.
pub const DOCUMENT_FORMAT: u32 = 17;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Tells two projects apart, whatever their folders are called.
    pub id: String,
    /// The [`DOCUMENT_FORMAT`] its document was written with. Locked per
    /// project, unlike the app's version: nobody edits it with an older
    /// format meanwhile.
    pub format: u32,
}

impl Manifest {
    /// The manifest of a new project, of this build's format.
    pub fn new(id: String) -> Self {
        Self {
            id,
            format: DOCUMENT_FORMAT,
        }
    }

    /// The manifest file's content.
    fn encoded(&self) -> Result<Vec<u8>> {
        persistence::encode_versioned(MANIFEST_MIGRATIONS, self)
    }
}

/// A file of the document, under the project's `.coollab` folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectFile {
    /// A session's `index`th file of changes.
    Segment { session: String, index: u32 },
    /// That a session is still there.
    Heartbeat { session: String, number: u64 },
    /// The whole document, named by who wrote it and what it holds.
    Snapshot { name: String },
}

impl ProjectFile {
    /// The extensions of the document's files: what a watcher of them looks
    /// for.
    pub const EXTENSIONS: [&str; 3] = ["segment", "json5", "loro"];

    /// What the file at `path`, in the project in `folder`, is; `None` for
    /// anything else.
    pub fn parse(folder: &Path, path: &Path) -> Option<Self> {
        let relative = path.strip_prefix(coollab_folder(folder)).ok()?;
        let parts: Vec<&str> = relative
            .components()
            .map(|component| match component {
                Component::Normal(part) => part.to_str(),
                _ => None,
            })
            .collect::<Option<_>>()?;
        match parts.as_slice() {
            ["snapshots", name] if name.ends_with(".loro") => Some(ProjectFile::Snapshot {
                name: (*name).to_owned(),
            }),
            ["sync", session, file] => {
                let session = (*session).to_owned();
                if let Some(index) = file.strip_suffix(".segment") {
                    return Some(ProjectFile::Segment {
                        session,
                        index: index.parse().ok()?,
                    });
                }
                let number = file.strip_prefix("heartbeat-")?.strip_suffix(".json5")?;
                Some(ProjectFile::Heartbeat {
                    session,
                    number: number.parse().ok()?,
                })
            }
            _ => None,
        }
    }

    /// Where it is in the project in `folder`.
    pub fn path(&self, folder: &Path) -> PathBuf {
        match self {
            ProjectFile::Segment { session, index } => {
                session_folder(folder, session).join(format!("{index}.segment"))
            }
            ProjectFile::Heartbeat { session, number } => {
                session_folder(folder, session).join(format!("heartbeat-{number}.json5"))
            }
            ProjectFile::Snapshot { name } => snapshots_folder(folder).join(name),
        }
    }
}

/// What holds the document: the sessions' segments, the snapshots.
pub fn coollab_folder(folder: &Path) -> PathBuf {
    folder.join(".coollab")
}

/// Where the session `session` writes its segments and heartbeats.
pub fn session_folder(folder: &Path, session: &str) -> PathBuf {
    sync_folder(folder).join(session)
}

fn sync_folder(folder: &Path) -> PathBuf {
    coollab_folder(folder).join("sync")
}

fn snapshots_folder(folder: &Path) -> PathBuf {
    coollab_folder(folder).join("snapshots")
}

/// The session's name in the folder: its Loro peer id, drawn at random for
/// each session.
pub fn session(loro: &LoroDoc) -> String {
    session_name(loro.peer_id())
}

/// The whole document as one session found it, ready to write.
pub struct Snapshot {
    file: ProjectFile,
    bytes: Vec<u8>,
}

impl Snapshot {
    /// Everything `loro` holds, named by its session and what it holds, so
    /// two sessions never write the same one.
    pub fn of(loro: &LoroDoc) -> Result<Self> {
        Self::exported(loro, ExportMode::Snapshot)
    }

    /// What `loro` holds now, without the history that led there: neither
    /// what was deleted nor what a value held before is in it.
    fn of_current_state(loro: &LoroDoc) -> Result<Self> {
        Self::exported(loro, ExportMode::shallow_snapshot(&loro.oplog_frontiers()))
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    fn exported(loro: &LoroDoc, mode: ExportMode) -> Result<Self> {
        let bytes = loro
            .export(mode)
            .internal_context("could not export the project")?;
        let frontiers = utils::stable_hash(&format!("{:?}", loro.oplog_frontiers()));
        let file = ProjectFile::Snapshot {
            name: format!("{}-{frontiers:016x}.loro", session(loro)),
        };
        Ok(Self { file, bytes })
    }

    fn write(&self, folder: &Path) -> Result<()> {
        utils::write_atomically(&self.file.path(folder), &self.bytes)
    }
}

/// Makes `folder` a project holding `snapshot`, if any. Refuses a folder
/// that already holds anything but what the OS or a sync client adds: a
/// project is never written over.
pub fn create(folder: &Path, manifest: &Manifest, snapshot: Option<&Snapshot>) -> Result<()> {
    let holds_something = utils::dir_entries(folder)?
        .iter()
        .any(|entry| !utils::is_os_or_sync_metadata(entry));
    if holds_something {
        return Err(user_error!("'{}' is not empty", folder.display())
            .fix("choose a new folder, or an empty one"));
    }
    if let Some(snapshot) = snapshot {
        // First, so a folder holding a manifest always holds the document.
        snapshot.write(folder)?;
    }
    write_manifest(folder, manifest)
}

/// The files of a project folder, by their path in it.
pub type ProjectFolderFiles = Vec<(PathBuf, Vec<u8>)>;

/// The files of a new project, of an id of its own, holding what `loro`
/// holds now without its history (`286-Bug Report Project.md`).
pub fn new_project_files(loro: &LoroDoc) -> Result<ProjectFolderFiles> {
    let snapshot = Snapshot::of_current_state(loro)?;
    Ok(vec![
        (snapshot.file.path(Path::new("")), snapshot.bytes),
        (PathBuf::from(MANIFEST), Manifest::new(new_id()?).encoded()?),
    ])
}

/// A new project's id.
pub(super) fn new_id() -> Result<String> {
    random_id().context("could not draw a random id for the project")
}

/// Makes `folder` a project, whatever it holds already: a new project's
/// first save, written after its first changes and the files they brought
/// in.
pub fn write_manifest(folder: &Path, manifest: &Manifest) -> Result<()> {
    persistence::write(&folder.join(MANIFEST), &manifest.encoded()?)
}

/// Gives the project at `to` the files the one at `from` stores: moved when
/// `from` is going away, which is quick on one drive, copied otherwise.
pub fn bring_assets(from: &Path, to: &Path, moving: bool) -> Result<()> {
    let (source, target) = (from.join(ASSETS_FOLDER), to.join(ASSETS_FOLDER));
    if !source.is_dir() || (moving && std::fs::rename(&source, &target).is_ok()) {
        return Ok(());
    }
    utils::create_folder(&target)?;
    for file in utils::dir_entries(&source)? {
        // Only the files the project stores, never what a sync client added.
        if !file.is_file() || utils::is_os_or_sync_metadata(&file) {
            continue;
        }
        let name = file
            .file_name()
            .with_internal_context(|| format!("'{}' has no name", file.display()))?;
        std::fs::copy(&file, target.join(name))
            .with_context(|| format!("could not copy '{}'", file.display()))?;
    }
    Ok(())
}

/// A project as opening it found it.
pub struct Opened {
    pub id: String,
    /// The [`DOCUMENT_FORMAT`] its manifest recorded when it was opened.
    pub format: u32,
    /// Whether its folder exists: a new project's is created by its first
    /// change, so one left empty leaves nothing behind.
    pub on_disk: bool,
    /// Whether it is a project made just now ([`Opened::new`]), which opening gives a first scene.
    pub is_new: bool,
    pub loro: LoroDoc,
    /// What the user should know although the project opened: a change lost
    /// to a crash, history that could not be tidied up.
    pub warnings: Vec<Error>,
    /// The newest heartbeat of each session found, by session: who may be
    /// here, before the first ones are read.
    pub heartbeats: Vec<(String, Heartbeat)>,
    pub consolidation: Option<Consolidation>,
}

impl Opened {
    /// A project with nothing in it yet, not on disk.
    pub fn new(id: String) -> Self {
        Self {
            id,
            format: DOCUMENT_FORMAT,
            on_disk: false,
            is_new: true,
            loro: LoroDoc::new(),
            warnings: Vec::new(),
            heartbeats: Vec::new(),
            consolidation: None,
        }
    }
}

/// The snapshot opening wrote of everything it read, as the version it
/// holds, and the files it covers: every older snapshot, and every segment
/// no session will append to again - its session wrote a newer one, or is
/// gone. Those are deleted once every live session holds that version.
#[derive(Debug)]
pub struct Consolidation {
    pub version: VersionVector,
    pub covers: Vec<PathBuf>,
}

/// The document's files a project folder holds, listed once.
#[derive(Default)]
struct Listing {
    snapshots: Vec<PathBuf>,
    sessions: BTreeMap<String, SessionFiles>,
}

#[derive(Default)]
struct SessionFiles {
    /// By index.
    segments: BTreeMap<u32, PathBuf>,
    heartbeats: Vec<PathBuf>,
}

impl Listing {
    fn of(folder: &Path) -> Result<Self> {
        let mut listing = Listing::default();
        let files = utils::dir_entries(&snapshots_folder(folder))?
            .into_iter()
            .chain(
                utils::dir_entries(&sync_folder(folder))?
                    .iter()
                    // A cloud drive puts files of its own beside the sessions'
                    // folders (Google Drive's `desktop.ini`).
                    .filter(|session| session.is_dir())
                    .map(|session| utils::dir_entries(session))
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .flatten(),
            );
        for path in files {
            match ProjectFile::parse(folder, &path) {
                Some(ProjectFile::Snapshot { .. }) => listing.snapshots.push(path),
                Some(ProjectFile::Segment { session, index }) => {
                    listing
                        .sessions
                        .entry(session)
                        .or_default()
                        .segments
                        .insert(index, path);
                }
                Some(ProjectFile::Heartbeat { session, .. }) => {
                    listing
                        .sessions
                        .entry(session)
                        .or_default()
                        .heartbeats
                        .push(path);
                }
                None => {}
            }
        }
        Ok(listing)
    }

    /// Merges every snapshot and every segment into `loro`.
    fn read_into(&self, loro: &LoroDoc, warnings: &mut Vec<Error>) -> Result<()> {
        for snapshot in &self.snapshots {
            let bytes = utils::read_file(snapshot)?.unwrap_or_default();
            loro.import(&bytes)
                .with_context(|| format!("'{}' is damaged", snapshot.display()))
                .fix("restore the project from a backup")?;
        }
        for files in self.sessions.values() {
            read_segments(loro, files.segments.values(), warnings)?;
        }
        Ok(())
    }
}

/// The document the project in `folder` holds, read and nothing else: what
/// opening starts with, for a test.
#[cfg(test)]
pub fn read_document(folder: &Path) -> Result<(LoroDoc, Vec<Error>)> {
    let loro = LoroDoc::new();
    let mut warnings = Vec::new();
    Listing::of(folder)?.read_into(&loro, &mut warnings)?;
    Ok((loro, warnings))
}

/// Reads the project in `folder` into a new document, and consolidates it
/// when there is something to fold.
pub fn open(folder: &Path) -> Result<Opened> {
    let not_a_project = || {
        user_error!("'{}' is not a Coollab project", folder.display())
            .fix(format!("open a folder holding a {MANIFEST} file"))
    };
    let manifest: Manifest =
        persistence::read_versioned(&folder.join(MANIFEST), MANIFEST_MIGRATIONS)?
            .ok_or_else(not_a_project)?;
    if manifest.format > DOCUMENT_FORMAT {
        return Err(user_error!(
            "'{}' was saved by a newer Coollab: its format is {}, this one reads up to {DOCUMENT_FORMAT}",
            folder.display(),
            manifest.format
        )
        .fix("open it with the newer Coollab it was made with"));
    }
    let listing = Listing::of(folder)?;
    let loro = LoroDoc::new();
    let mut warnings = Vec::new();
    listing.read_into(&loro, &mut warnings)?;

    let now = utils::now_unix_seconds();
    let mut heartbeats = Vec::new();
    let mut covers: Vec<PathBuf> = listing.snapshots.clone();
    for (session, files) in &listing.sessions {
        let heartbeat = files
            .heartbeats
            .iter()
            .filter_map(|path| read_heartbeat(path))
            .max_by_key(|heartbeat| heartbeat.written_at_unix_seconds);
        let is_live = heartbeat
            .as_ref()
            .is_some_and(|heartbeat| heartbeat.is_fresh(now));
        // Only the newest segment of a session still there may grow.
        let closed = if is_live {
            files.segments.len().saturating_sub(1)
        } else {
            files.segments.len()
        };
        covers.extend(files.segments.values().take(closed).cloned());
        if !is_live {
            covers.extend(files.heartbeats.iter().cloned());
        }
        if let Some(heartbeat) = heartbeat {
            heartbeats.push((session.clone(), heartbeat));
        }
    }
    let folds_something =
        covers.iter().any(|file| !listing.snapshots.contains(file)) || listing.snapshots.len() > 1;
    let consolidation = if folds_something {
        match Snapshot::of(&loro).and_then(|snapshot| snapshot.write(folder)) {
            Ok(()) => Some(Consolidation {
                version: loro.oplog_vv(),
                covers,
            }),
            Err(error) => {
                warnings.push(could_not_tidy_up(error));
                None
            }
        }
    } else {
        None
    };
    Ok(Opened {
        id: manifest.id,
        format: manifest.format,
        on_disk: true,
        is_new: false,
        loro,
        warnings,
        heartbeats,
        consolidation,
    })
}

/// Records this build's format in the manifest of the project `opened` read from `folder`: from
/// now on it may hold what an older build would misread, which they then refuse. Only once its
/// document has been read: a project this build cannot read must keep its format.
pub fn upgrade_format(folder: &Path, opened: &Opened) -> Result<()> {
    if opened.format >= DOCUMENT_FORMAT {
        return Ok(());
    }
    write_manifest(
        folder,
        &Manifest {
            id: opened.id.clone(),
            format: DOCUMENT_FORMAT,
        },
    )
    .with_context(|| format!("could not upgrade '{}'", folder.display()))
    .fix("check the project's folder is writable")
}

/// What failing to consolidate, or to delete what a consolidation covers,
/// says.
pub fn could_not_tidy_up(error: Error) -> Error {
    error
        .context("could not tidy up the project's history")
        .fix("check the project's folder is writable")
}

/// Merges the records of `segments` into `loro`. A torn last record is one
/// a crash cut short, which the user is told about.
fn read_segments<'a>(
    loro: &LoroDoc,
    segments: impl Iterator<Item = &'a PathBuf>,
    warnings: &mut Vec<Error>,
) -> Result<()> {
    for segment in segments {
        let records =
            persistence::read_records(segment).fix("restore the project from a backup")?;
        // At once: imported one by one, thousands of small records are slow.
        loro.import_batch(&records.records)
            .with_context(|| format!("'{}' is damaged", segment.display()))
            .fix("restore the project from a backup")?;
        if records.torn_tail {
            tracing::debug!("the last record of '{}' is torn", segment.display());
            warnings.push(
                user_error!(
                    "the last change before Coollab closed unexpectedly could not be recovered"
                )
                .fix("make that change again"),
            );
        }
    }
    Ok(())
}
