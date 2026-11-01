//! Project files: every change is saved as it is made, the project the
//! editor had open is there again after a restart - whatever happened to the
//! last write - and what another session writes into the folder shows while
//! the project is open.

use super::{connect, generator_into_post, place, undo, wires};
use crate::command::commands::{graph, project, user_settings};
use crate::document::{
    ASSETS_FOLDER, AssetFile, AssetId, Document, Edit, NodeId, Person, derive_definitions,
};
use crate::project::{ImportMode, MANIFEST, now_unix_seconds};
use crate::test_harness::TestEditor;
use crate::whos_here::live_persons;
use egui::{Pos2, Vec2};
use loro::{LoroDoc, VersionVector};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn folder(editor: &TestEditor) -> PathBuf {
    editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .folder()
        .to_owned()
}

/// Every file under `folder`, at any depth.
fn files_under(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

/// The one segment this session wrote to.
fn segment(editor: &TestEditor) -> PathBuf {
    let segments: Vec<PathBuf> = files_under(&folder(editor).join(".coollab").join("sync"))
        .into_iter()
        .filter(|file| {
            file.extension()
                .is_some_and(|extension| extension == "segment")
        })
        .collect();
    assert_eq!(segments.len(), 1);
    segments[0].clone()
}

#[test]
fn every_change_is_there_after_a_restart() {
    let mut editor = TestEditor::new();
    let (generator, post) = generator_into_post(&mut editor);
    let node = place(&mut editor, "post.fs", Pos2::new(40.0, 50.0));
    connect(&mut editor, post, node, "inputImage");
    editor.settle();
    let wired = wires(&editor);

    let editor = editor.restart();
    let graph = editor.document().graph();
    assert!(graph.contains(generator) && graph.contains(post));
    assert_eq!(graph.node(node).unwrap().pos, Pos2::new(40.0, 50.0));
    assert_eq!(wires(&editor), wired);
    assert!(
        !editor.history().can_undo(),
        "undo lasts the session it was made in"
    );
}

/// What a project is read from is folded into one snapshot when it opens,
/// so a project does not grow a file per session.
/// Another session of the project, writing into its folder as another
/// window would, or a teammate's copy synced in: a document of its own,
/// built from what the folder holds.
struct Teammate {
    document: Document,
    written: VersionVector,
    segment: PathBuf,
    folder: PathBuf,
}

impl Teammate {
    fn join(folder: &Path) -> Self {
        let loro = LoroDoc::new();
        for file in files_under(&folder.join(".coollab")) {
            match file.extension().and_then(|extension| extension.to_str()) {
                Some("loro") => loro
                    .import(&std::fs::read(&file).unwrap())
                    .map(|_| ())
                    .unwrap(),
                Some("segment") => {
                    let records = persistence::read_records(&file).unwrap().records;
                    loro.import_batch(&records).map(|_| ()).unwrap();
                }
                _ => {}
            }
        }
        let written = loro.oplog_vv();
        let segment = folder
            .join(".coollab")
            .join("sync")
            .join(format!("{:016x}", loro.peer_id()))
            .join("0.segment");
        let definitions = derive_definitions(&loro).unwrap();
        Self {
            document: Document::from_loro(loro, definitions).unwrap(),
            written,
            segment,
            folder: folder.to_owned(),
        }
    }

    /// Writes from now on into a new segment, as a session does every 30 s.
    fn next_segment(&mut self) -> PathBuf {
        let index: u32 = self
            .segment
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let next = self
            .segment
            .with_file_name(format!("{}.segment", index + 1));
        std::mem::replace(&mut self.segment, next)
    }

    /// Writes `edit` as a snapshot of everything the teammate holds, as
    /// consolidating does, rather than into its segment.
    fn apply_as_snapshot(&mut self, edit: Edit) {
        edit.apply(&mut self.document).unwrap();
        self.document.commit(None);
        let (snapshot, _) = self.document.snapshot().unwrap();
        let path = self
            .folder
            .join(".coollab")
            .join("snapshots")
            .join(format!("{}-teammate.loro", self.session()));
        utils::write_atomically(&path, &snapshot).unwrap();
    }

    fn session(&self) -> String {
        format!("{:016x}", self.document.loro().peer_id())
    }

    /// Records who the teammate is, as a session does when it starts.
    fn introduce(&mut self, name: &str) {
        self.apply(Edit::RecordSession {
            session: self.session(),
            person: Person {
                name: name.to_owned(),
                machine_id: "the teammate's machine".to_owned(),
            },
        });
    }

    /// Says the teammate was here `seconds_ago`.
    fn beat(&self, seconds_ago: u64) {
        self.beat_holding(seconds_ago, &[]);
    }

    /// Says the teammate was here `seconds_ago`, holding `snapshots`.
    fn beat_holding(&self, seconds_ago: u64, snapshots: &[String]) {
        let heartbeat = serde_json::json!({
            "written_at_unix_seconds": now_unix_seconds() - seconds_ago,
            "snapshots": snapshots,
        })
        .to_string();
        let path = self.segment.with_file_name("heartbeat-0.json5");
        utils::write_atomically(&path, heartbeat.as_bytes()).unwrap();
    }

    /// Makes `edit` and appends it to the teammate's segment.
    fn apply(&mut self, edit: Edit) {
        edit.apply(&mut self.document).unwrap();
        self.document.commit(None);
        let (changes, written) = self.document.changes_since(&self.written).unwrap().unwrap();
        persistence::append_record(&self.segment, &changes).unwrap();
        self.written = written;
    }
}

fn node_pos(editor: &TestEditor, node: NodeId) -> Pos2 {
    editor.document().node(node).unwrap().pos
}

/// What another session writes shows in the open project, without opening
/// it again.
#[test]
fn another_sessions_change_shows_while_the_project_is_open() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();

    let mut teammate = Teammate::join(&folder(&editor));
    let to = Pos2::new(300.0, 100.0);
    teammate.apply(Edit::MoveNode { id: node, to });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, node) == to
    });
}

/// Undo takes back what I did, never what a teammate did meanwhile.
#[test]
fn undo_takes_back_my_change_and_never_a_teammates() {
    let mut editor = TestEditor::new();
    let mine = place(&mut editor, "generator.fs", Pos2::ZERO);
    let theirs = place(&mut editor, "generator.fs", Pos2::new(500.0, 0.0));
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let moved = Pos2::new(500.0, 300.0);
    teammate.apply(Edit::MoveNode {
        id: theirs,
        to: moved,
    });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, theirs) == moved
    });

    editor
        .run_command(graph::MoveNodesBy {
            nodes: BTreeSet::from([mine]),
            delta: Vec2::new(10.0, 10.0),
        })
        .unwrap();
    undo(&mut editor);
    assert_eq!(node_pos(&editor, mine), Pos2::ZERO);
    assert_eq!(node_pos(&editor, theirs), moved);
}

/// A session says who it is, in the document, for the others to show.
#[test]
fn a_session_records_who_it_is() {
    let editor = TestEditor::new();
    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .to_owned();
    let person = editor.document().person(&session).unwrap();
    assert!(!person.name.is_empty());
}

/// Who else is here: a teammate whose heartbeat is fresh, and not one whose
/// last heartbeat is old.
#[test]
fn a_teammate_is_here_while_their_heartbeat_is_fresh() {
    let mut editor = TestEditor::new();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.introduce("Bob (laptop)");
    teammate.beat(0);
    let names = |editor: &TestEditor| -> Vec<String> {
        let project = editor.projects().current.as_ref().unwrap();
        live_persons(project, editor.document())
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    editor.step_until("Bob is here", |editor| names(editor) == ["Bob (laptop)"]);

    let mut away = Teammate::join(&folder(&editor));
    away.introduce("Alice (desktop)");
    away.beat(3600);
    editor.step_until("Alice's session is read", |editor| {
        editor.document().person(&away.session()).is_some()
    });
    assert_eq!(names(&editor), ["Bob (laptop)"]);
}

/// A session says it is here with a file of its own, never one rewritten.
#[test]
fn a_session_writes_its_heartbeat() {
    let mut editor = TestEditor::new();
    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .to_owned();
    let own = folder(&editor).join(".coollab").join("sync").join(session);
    editor.step_until("a heartbeat is written", |_| {
        files_under(&own)
            .iter()
            .any(|file| utils::display_filename(file).starts_with("heartbeat-"))
    });
}

/// The editor's own snapshot, written when it opened the project.
fn own_snapshot(editor: &TestEditor) -> String {
    let project = editor.projects().current.as_ref().unwrap();
    project
        .held_snapshots()
        .iter()
        .find(|name| name.starts_with(project.session()))
        .unwrap()
        .clone()
}

/// Opening folds what a session that is gone wrote into one snapshot, and
/// with nobody else here, deletes it: the project opens from the snapshot.
#[test]
fn opening_folds_a_gone_sessions_files_into_one_snapshot() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::MoveNode {
        id: node,
        to: Pos2::new(100.0, 0.0),
    });
    let first = teammate.next_segment();
    let to = Pos2::new(200.0, 0.0);
    teammate.apply(Edit::MoveNode { id: node, to });
    teammate.beat(3600);
    let second = teammate.segment.clone();

    let mut editor = editor.restart();
    editor.step_until("the teammate's files are gone", |_| {
        !first.exists() && !second.exists()
    });
    assert_eq!(node_pos(&editor, node), to);
    let snapshots = files_under(&folder(&editor).join(".coollab").join("snapshots"));
    assert_eq!(snapshots.len(), 1);

    let editor = editor.restart();
    assert_eq!(node_pos(&editor, node), to);
}

/// What a consolidation covers goes only once every session still here holds
/// its snapshot, and a segment such a session may still append to never goes.
#[test]
fn covered_files_wait_for_every_session_still_here() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::MoveNode {
        id: node,
        to: Pos2::new(100.0, 0.0),
    });
    let closed = teammate.next_segment();
    teammate.apply(Edit::MoveNode {
        id: node,
        to: Pos2::new(200.0, 0.0),
    });
    teammate.beat(0);

    let mut editor = editor.restart();
    editor.settle();
    assert!(
        closed.exists(),
        "the teammate does not hold the snapshot yet"
    );

    teammate.beat_holding(0, &[own_snapshot(&editor)]);
    editor.step_until("the closed segment is gone", |_| !closed.exists());
    assert!(
        teammate.segment.exists(),
        "the teammate may still append to it"
    );
}

/// A snapshot another session wrote is merged in when it arrives.
#[test]
fn a_teammates_snapshot_is_merged_when_it_arrives() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let to = Pos2::new(0.0, 300.0);
    teammate.apply_as_snapshot(Edit::MoveNode { id: node, to });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, node) == to
    });
}

/// Imports the image at `path` linked, left where it is.
fn link(editor: &mut TestEditor, path: &Path) -> AssetId {
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(path)
        .unwrap();
    editor
        .run_command(user_settings::Set {
            id: "import_ask_above_in_megabytes".to_owned(),
            value: serde_json::json!(0),
        })
        .unwrap();
    editor
        .run_command(project::Import {
            paths: vec![path.to_owned()],
            large_files: Some(ImportMode::Link),
            place_at: None,
        })
        .unwrap();
    editor.settle();
    *editor.document().assets().keys().next().unwrap()
}

/// A linked file this machine can't find is published, for whoever has it to
/// copy in; found again, it is taken back.
#[test]
fn a_missing_link_is_published_for_the_others() {
    let mut editor = TestEditor::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("clip.png");
    let asset = link(&mut editor, &path);
    let machine_id = editor.settings().machine_id.clone();
    let published = |editor: &TestEditor| {
        editor
            .document()
            .missing_for(asset)
            .is_some_and(|missing| missing.contains_key(&machine_id))
    };

    let moved = elsewhere.path().join("moved.png");
    std::fs::rename(&path, &moved).unwrap();
    editor.step_until("the missing file is published", |editor| published(editor));
    while editor.take_error().is_some() {}

    std::fs::rename(&moved, &path).unwrap();
    editor.step_until("it is taken back", |editor| !published(editor));
}

/// One who has a linked file a teammate misses copies it into the project,
/// where the teammate's sync brings it: the asset is stored from then on.
#[test]
fn a_link_a_teammate_misses_is_copied_in() {
    let mut editor = TestEditor::new();
    editor.set_claim_settles_after(std::time::Duration::ZERO);
    let elsewhere = tempfile::tempdir().unwrap();
    let asset = link(&mut editor, &elsewhere.path().join("clip.png"));

    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::SetMissing {
        asset,
        machine_id: "the teammate's machine".to_owned(),
        person: Some("Bob (laptop)".to_owned()),
    });
    editor.step_until("the file is copied in", |editor| {
        matches!(
            editor.document().asset(asset).map(|asset| &asset.file),
            Some(AssetFile::Stored { .. })
        )
    });
    let stored = editor.document().asset(asset).unwrap();
    assert!(folder(&editor).join(stored.path(asset)).is_file());
    assert!(
        editor
            .document()
            .missing_for(asset)
            .is_none_or(|missing| missing.is_empty())
    );
    assert!(editor.document().claim(asset).is_none());
}

/// Each session writes only its own changes: one merged in from another is
/// never written into this session's segments as well.
#[test]
fn a_teammates_changes_never_go_into_my_segments() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let to = Pos2::new(0.0, 200.0);
    teammate.apply(Edit::MoveNode { id: node, to });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, node) == to
    });
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    editor.settle();

    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .to_owned();
    let mine = LoroDoc::new();
    for segment in files_under(&folder(&editor).join(".coollab").join("sync").join(session)) {
        let records = persistence::read_records(&segment).unwrap().records;
        mine.import_batch(&records).map(|_| ()).unwrap();
    }
    let teammate_peer = teammate.document.loro().peer_id();
    assert!(mine.oplog_vv().get(&teammate_peer).is_none());
}

/// A crash in the middle of writing the last change loses that change only,
/// and says so.
#[test]
fn a_change_cut_short_by_a_crash_is_lost_with_a_warning() {
    let mut editor = TestEditor::new();
    let kept = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut bytes = std::fs::read(segment(&editor)).unwrap();
    bytes.extend_from_slice(&[200, 0, 0, 0, 1, 2, 3]);
    std::fs::write(segment(&editor), bytes).unwrap();

    let mut editor = editor.restart();
    assert!(editor.document().graph().contains(kept));
    let warning = editor.take_error().unwrap();
    assert_eq!(warning.kind(), utils::ErrorKind::User);
    assert!(editor.take_error().is_none());
}

/// Damage in the middle of the history is not a write cut short: the
/// project is not opened from what is left, and the user is told which file.
#[test]
fn a_damaged_project_is_not_opened() {
    let mut editor = TestEditor::new();
    // Settled in between, so each is a record of its own.
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let damaged = folder(&editor);
    let mut bytes = std::fs::read(segment(&editor)).unwrap();
    bytes[12] ^= 0xFF;
    std::fs::write(segment(&editor), bytes).unwrap();

    let mut editor = editor.restart();
    assert!(editor.take_error().is_some());
    assert_ne!(
        folder(&editor),
        damaged,
        "a new project was started instead"
    );
    assert_eq!(editor.document().graph().nodes().count(), 0);
}

#[test]
fn a_new_project_is_empty_and_the_last_one_stays_recent() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let first = folder(&editor);

    editor.run_command(project::New).unwrap();
    assert_eq!(editor.document().graph().nodes().count(), 0);
    assert_ne!(folder(&editor), first);
    assert_eq!(editor.settings().recent_projects[1], first);

    editor
        .run_command(project::Open {
            path: first.join(MANIFEST),
        })
        .unwrap();
    assert_eq!(editor.document().graph().nodes().count(), 1);
}

/// "Save as" on an untitled project moves it: what was made there is in the
/// new folder, the untitled one is gone, and changes keep being saved.
#[test]
fn saving_an_untitled_project_as_moves_it() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);
    let untitled = folder(&editor);
    let target = tempfile::tempdir().unwrap();
    let saved = target.path().join("My project");

    editor
        .run_command(project::SaveAs {
            path: saved.clone(),
        })
        .unwrap();
    assert_eq!(folder(&editor), saved);
    assert!(!untitled.exists());
    assert!(saved.join(MANIFEST).exists());
    place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();

    let editor = editor.restart();
    assert_eq!(folder(&editor), saved);
    assert_eq!(editor.document().graph().nodes().count(), 2);
    assert!(!editor.settings().recent_projects.contains(&untitled));
}

/// A project is never written over.
#[test]
fn saving_as_into_a_folder_that_holds_something_is_refused() {
    let mut editor = TestEditor::new();
    let target = tempfile::tempdir().unwrap();
    std::fs::write(target.path().join("notes.txt"), "mine").unwrap();
    let before = folder(&editor);

    let result = editor.run_command(project::SaveAs {
        path: target.path().to_owned(),
    });
    assert!(result.is_err());
    assert_eq!(folder(&editor), before);
}

/// The files an untitled project stores go with it.
#[test]
fn saving_an_untitled_project_as_brings_its_files() {
    let mut editor = TestEditor::new();
    let untitled = folder(&editor);
    let assets = untitled.join(ASSETS_FOLDER);
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::write(assets.join("0.png"), "image").unwrap();
    let target = tempfile::tempdir().unwrap();
    let saved = target.path().join("My project");

    editor
        .run_command(project::SaveAs {
            path: saved.clone(),
        })
        .unwrap();
    let read = std::fs::read(saved.join(ASSETS_FOLDER).join("0.png")).unwrap();
    assert_eq!(read, b"image");
}
