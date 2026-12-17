//! Several sessions writing one project, as two windows or teammates sharing
//! its folder through a sync client would: what one writes shows in the
//! others, each says who it is and that it is still there, history is
//! tidied up only once every session still here holds what replaces it, and
//! a linked file one misses is copied in by one who has it
//! (`207-Project Document and Sync.md`). The other session is a `Teammate`:
//! two test editors can't run at once, so it is a document of its own
//! writing into the folder as a session does.

use super::project::{files_under, folder};
use super::{connect, place, undo};
use crate::command::commands::{
    asset as asset_commands, conflicts, graph, project, switcher, user_settings,
};
use crate::document::test_support::scene_kind;
use crate::document::{
    AssetFile, AssetId, AuthoredIdMinter, CellSettlement, Conflict, Document, Edit, Field,
    FieldConflict, GridCell, NodeId, OrphanConflict, OrphanSettlement, Person, SceneId,
    derive_entries, input_id, session_name,
};
use crate::project::{
    Heartbeat, ImportMode, ProjectFile, ReadFromOthers, read_document, write_heartbeat,
};
use crate::test_harness::TestEditor;
use crate::whos_here::live_persons;
use coollab_formats::{GridColumnId, LayerId};
use egui::{Pos2, Vec2};
use loro::{ExportMode, LoroDoc};
use slots::SlotId;
use slots::prelude::{NumberValue, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Another session of the project, writing into its folder as another
/// window would, or a teammate's copy synced in: a document of its own,
/// built from what the folder holds.
struct Teammate {
    document: Document,
    /// How many of its own changes its segments hold.
    written: i32,
    segment: PathBuf,
    folder: PathBuf,
}

impl Teammate {
    fn join(folder: &Path) -> Self {
        let (loro, _) = read_document(folder).unwrap();
        let segment = ProjectFile::Segment {
            session: session_name(loro.peer_id()),
            index: 0,
        }
        .path(folder);
        let scenes = derive_entries(&loro).unwrap();
        Self {
            document: Document::from_loro(loro, scenes).unwrap(),
            written: 0,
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
        let snapshot = self.document.loro().export(ExportMode::Snapshot).unwrap();
        let path = ProjectFile::Snapshot {
            name: format!("{}-teammate.loro", self.session()),
        }
        .path(&self.folder);
        utils::write_atomically(&path, &snapshot).unwrap();
    }

    fn session(&self) -> String {
        session_name(self.document.loro().peer_id())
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

    /// Says the teammate was here `seconds_ago`, holding what its document
    /// holds.
    fn beat(&self, seconds_ago: u64) {
        let mut heartbeat = Heartbeat::new(&self.document.loro().oplog_vv());
        heartbeat.written_at_unix_seconds -= seconds_ago;
        write_heartbeat(&self.folder, &self.session(), 0, &heartbeat).unwrap();
    }

    /// Makes `edit` and appends it to the teammate's segment.
    fn apply(&mut self, edit: Edit) {
        let record = self.change(edit);
        persistence::append_record(&self.segment, &record).unwrap();
    }

    /// Makes `edit`, answering the record it would append, unwritten: for a
    /// test to deliver it late, out of order, or half.
    fn change(&mut self, edit: Edit) -> Vec<u8> {
        edit.apply(&mut self.document).unwrap();
        let (changes, written) = self
            .document
            .own_changes_since(self.written)
            .unwrap()
            .unwrap();
        self.written = written;
        changes
    }

    /// Merges in what the other sessions wrote into the folder, as its own
    /// editor would.
    fn catch_up(&mut self) {
        let own = self.segment.parent().unwrap().to_owned();
        let records: Vec<Vec<u8>> = files_under(&self.folder.join(".coollab").join("sync"))
            .into_iter()
            .filter(|file| !file.starts_with(&own))
            .filter(|file| {
                file.extension()
                    .is_some_and(|extension| extension == "segment")
            })
            .flat_map(|file| persistence::read_records(&file).unwrap().records)
            .collect();
        self.document.import(&records).unwrap();
    }
}

/// A test editor whose project is on disk: a new one is created by its first
/// change.
fn editor_on_disk() -> TestEditor {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::new(-500.0, 0.0));
    editor.settle();
    editor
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
        .name()
        .to_owned();
    let person = editor.document().person(&session).unwrap();
    assert!(!person.name.is_empty());
}

/// Who else is here: a teammate whose heartbeat is fresh, and not one whose
/// last heartbeat is old.
#[test]
fn a_teammate_is_here_while_their_heartbeat_is_fresh() {
    let mut editor = editor_on_disk();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.introduce("Bob (laptop)");
    teammate.beat(0);
    let names = |editor: &TestEditor| -> Vec<String> {
        let project = editor.projects().current.as_ref().unwrap();
        live_persons(project.session(), editor.document())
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
    let mut editor = editor_on_disk();
    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .name()
        .to_owned();
    let own = folder(&editor).join(".coollab").join("sync").join(session);
    editor.step_until("a heartbeat is written", |_| {
        files_under(&own)
            .iter()
            .any(|file| utils::display_filename(file).starts_with("heartbeat-"))
    });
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
/// all it holds, and a segment such a session may still append to never goes.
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
    // A change the teammate has not read yet.
    place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    editor.settle();

    let mut editor = editor.restart();
    editor.settle();
    assert!(closed.exists(), "the teammate does not hold everything yet");

    teammate.catch_up();
    teammate.beat(0);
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

/// The machine that linked a file a teammate misses copies it into the
/// project, where the teammate's sync brings it: the asset is stored from
/// then on.
#[test]
fn a_link_a_teammate_misses_is_copied_in_by_the_one_who_linked_it() {
    let mut editor = TestEditor::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let asset = link(&mut editor, &elsewhere.path().join("clip.png"));

    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::SetMissing {
        asset,
        machine_id: "the teammate's machine".to_owned(),
        person: Some("Bob (laptop)".to_owned()),
    });
    editor.step_until("the file is copied in", |editor| is_stored(editor, asset));
    let stored = editor.document().asset(asset).unwrap();
    assert!(folder(&editor).join(stored.path(asset)).is_file());
    assert!(
        editor
            .document()
            .missing_for(asset)
            .is_none_or(|missing| missing.is_empty())
    );
}

fn is_stored(editor: &TestEditor, asset: AssetId) -> bool {
    matches!(
        editor.document().asset(asset).map(|asset| &asset.file),
        Some(AssetFile::Stored { .. })
    )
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
        .name()
        .to_owned();
    let mine = LoroDoc::new();
    for segment in files_under(&folder(&editor).join(".coollab").join("sync").join(session)) {
        let records = persistence::read_records(&segment).unwrap().records;
        mine.import_batch(&records).map(|_| ()).unwrap();
    }
    let teammate_peer = teammate.document.loro().peer_id();
    assert!(mine.oplog_vv().get(&teammate_peer).is_none());
}

fn own_segments(editor: &TestEditor) -> Vec<PathBuf> {
    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .name()
        .to_owned();
    files_under(&folder(editor).join(".coollab").join("sync").join(session))
        .into_iter()
        .filter(|file| {
            file.extension()
                .is_some_and(|extension| extension == "segment")
        })
        .collect()
}

/// Past its lifetime, a session writes into a new segment - a sync client
/// uploads a file only once it stops changing - and opening reads them all.
#[test]
fn a_session_writes_a_new_segment_once_the_current_one_is_old() {
    let mut editor = TestEditor::new();
    let first = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    editor.advance(Duration::from_secs(31));
    let second = place(&mut editor, "generator.fs", Pos2::new(300.0, 0.0));
    editor.settle();
    assert!(own_segments(&editor).len() >= 2);

    let editor = editor.restart();
    assert!(editor.document().contains(first));
    assert!(editor.document().contains(second));
}

/// A sync client may deliver a later segment first: its changes wait for the
/// ones they build on, then both show.
#[test]
fn segments_arriving_out_of_order_show_once_both_are_there() {
    let mut editor = editor_on_disk();
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let scene = editor.document().authored_scenes().next().unwrap().0;
    let node = crate::document::AuthoredIdMinter::new().unwrap().mint();
    let kind = scene_kind(&mut teammate.document, "generator.fs");
    let added = teammate.change(Edit::AddNode {
        id: node,
        scene,
        kind,
        pos: Pos2::ZERO,
    });
    let to = Pos2::new(250.0, 50.0);
    let moved = teammate.change(Edit::MoveNode { id: node, to });
    let first = teammate.next_segment();

    persistence::append_record(&teammate.segment, &moved).unwrap();
    for _ in 0..30 {
        editor.step();
    }
    assert!(
        !editor.document().contains(node),
        "its node has not arrived yet"
    );

    persistence::append_record(&first, &added).unwrap();
    editor.step_until("both changes show", |editor| {
        editor
            .document()
            .node(node)
            .is_some_and(|placed| placed.pos == to)
    });
}

/// A record its session is still writing is read once whole, never reported
/// as damage: a sync client or another window may show it half-written.
#[test]
fn a_record_still_being_written_is_read_once_whole() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let to = Pos2::new(0.0, 400.0);
    let change = teammate.change(Edit::MoveNode { id: node, to });
    let record = persistence::encode_record(&change).unwrap();
    let (start, rest) = record.split_at(record.len() / 2);

    utils::create_parent_folder(&teammate.segment).unwrap();
    std::fs::write(&teammate.segment, start).unwrap();
    for _ in 0..30 {
        editor.step();
    }
    assert_eq!(node_pos(&editor, node), Pos2::ZERO);

    std::fs::write(&teammate.segment, [start, rest].concat()).unwrap();
    editor.step_until("the move shows", |editor| node_pos(editor, node) == to);
}

/// A teammate's change arriving mid-gesture closes it: undo then takes back
/// what came after, not the whole drag.
#[test]
fn a_teammates_change_ends_my_gesture() {
    let mut editor = TestEditor::new();
    let mine = place(&mut editor, "generator.fs", Pos2::ZERO);
    let theirs = place(&mut editor, "generator.fs", Pos2::new(500.0, 0.0));
    editor.settle();
    let moves = |x: f32| graph::MoveNodes {
        moves: vec![egui_noodle::NodeMove {
            id: mine,
            to: Pos2::new(x, 0.0),
        }],
    };
    editor.run_command(moves(10.0)).unwrap();

    // Merged at once, as a change arriving mid-drag is: waiting for the
    // watcher would let the gesture time out by itself.
    let mut teammate = Teammate::join(&folder(&editor));
    let theirs_to = Pos2::new(500.0, 100.0);
    let change = teammate.change(Edit::MoveNode {
        id: theirs,
        to: theirs_to,
    });
    editor.merge_sessions(ReadFromOthers {
        records: vec![change],
        ..ReadFromOthers::default()
    });
    assert_eq!(node_pos(&editor, theirs), theirs_to);
    editor.run_command(moves(20.0)).unwrap();

    undo(&mut editor);
    assert_eq!(node_pos(&editor, mine), Pos2::new(10.0, 0.0));
}

/// A wire I drew into a UiNode a teammate deleted meanwhile is left out of
/// what shows and compiles: a normal state after a merge, not an error.
#[test]
fn a_wire_into_a_node_a_teammate_deleted_is_left_out() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::ZERO);
    let post = place(&mut editor, "post.fs", Pos2::new(300.0, 0.0));
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    connect(&mut editor, generator, post, "input_image");

    teammate.apply(Edit::RemoveNode(post));
    editor.step_until("the deletion shows", |editor| {
        !editor.document().contains(post)
    });
    assert!(editor.shown_graph().wires().is_empty());
    editor.settle();
}

/// Two sessions moving one UiNode at once end up agreeing on where it is.
#[test]
fn two_sessions_moving_one_node_end_up_agreeing() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::MoveNode {
        id: node,
        to: Pos2::new(0.0, 100.0),
    });
    editor
        .run_command(graph::MoveNodesBy {
            nodes: BTreeSet::from([node]),
            delta: Vec2::new(100.0, 0.0),
        })
        .unwrap();
    editor.settle();

    teammate.catch_up();
    let agreed = teammate.document.node(node).unwrap().pos;
    editor.step_until("both agree", |editor| node_pos(editor, node) == agreed);
}

/// Quitting tells the others at once: the session's heartbeats go.
#[test]
fn quitting_tells_the_others_at_once() {
    let editor = TestEditor::new();
    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .name()
        .to_owned();
    let own = folder(&editor).join(".coollab").join("sync").join(session);
    let _editor = editor.restart();
    let heartbeats = files_under(&own)
        .into_iter()
        .filter(|file| utils::display_filename(file).starts_with("heartbeat-"))
        .count();
    assert_eq!(heartbeats, 0);
}

/// However often the project is opened, its history stays one snapshot and
/// the segments written since.
#[test]
fn reopening_keeps_one_snapshot() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    for _ in 0..3 {
        editor = editor.restart();
        editor.step_until("the history is tidied up", |editor| {
            files_under(&folder(editor).join(".coollab").join("snapshots")).len() == 1
        });
    }
    assert!(editor.document().contains(node));
}

/// A link another machine made is theirs to copy in: this session leaves
/// it, unless asked to by hand.
#[test]
fn a_link_someone_else_made_is_left_to_them_unless_copied_by_hand() {
    let mut editor = TestEditor::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let asset = link(&mut editor, &elsewhere.path().join("clip.png"));
    let mut teammate = Teammate::join(&folder(&editor));
    let mut theirs = teammate.document.asset(asset).unwrap().clone();
    let AssetFile::Linked { linked_on, .. } = &mut theirs.file else {
        panic!("the asset is linked");
    };
    *linked_on = "the machine of Bob".to_owned();
    teammate.apply(Edit::UpdateAsset {
        id: asset,
        asset: theirs,
    });
    teammate.apply(Edit::SetMissing {
        asset,
        machine_id: "the machine of Alice".to_owned(),
        person: Some("Alice (desktop)".to_owned()),
    });
    editor.step_until("Alice's missing file is read", |editor| {
        editor.document().missing_for(asset).is_some()
    });
    for _ in 0..30 {
        editor.step();
    }
    editor.settle();
    assert!(!is_stored(&editor, asset));

    editor
        .run_command(asset_commands::CopyIn { asset })
        .unwrap();
    editor.step_until("the file is copied in", |editor| is_stored(editor, asset));
}

/// A link this machine misses too is not this machine's to copy in.
#[test]
fn a_link_i_miss_too_is_not_copied_in() {
    let mut editor = TestEditor::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("clip.png");
    let asset = link(&mut editor, &path);
    std::fs::remove_file(&path).unwrap();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::SetMissing {
        asset,
        machine_id: "the machine of Alice".to_owned(),
        person: Some("Alice (desktop)".to_owned()),
    });
    let machine_id = editor.settings().machine_id.clone();
    editor.step_until("both miss it", |editor| {
        editor
            .document()
            .missing_for(asset)
            .is_some_and(|missing| missing.len() == 2 && missing.contains_key(&machine_id))
    });
    for _ in 0..30 {
        editor.step();
    }
    assert!(!is_stored(&editor, asset));
    while editor.take_error().is_some() {}
}

/// The conflicts not settled yet.
fn conflicts(editor: &TestEditor) -> Vec<(u64, Conflict)> {
    let project = editor.projects().current.as_ref().unwrap();
    project
        .session()
        .conflicts()
        .iter()
        .map(|(id, conflict)| (*id, conflict.clone()))
        .collect()
}

/// The one conflict not settled yet, on a field.
fn field_conflict(editor: &TestEditor) -> (u64, FieldConflict) {
    let [(id, Conflict::Field(conflict))] = &conflicts(editor)[..] else {
        panic!("one conflict on a field expected: {:?}", conflicts(editor));
    };
    (*id, (**conflict).clone())
}

/// Moves the UiNode `node` to `to` in the editor, as a drag would.
fn move_to(editor: &mut TestEditor, node: NodeId, to: Pos2) {
    editor
        .run_command(graph::MoveNodes {
            moves: vec![egui_noodle::NodeMove { id: node, to }],
        })
        .unwrap();
    editor.settle();
}

/// The editor and a teammate who joined before it, both moving one UiNode:
/// the editor's value, then the teammate's, which the editor merges.
fn both_move(editor: &mut TestEditor, node: NodeId, mine: Pos2, theirs: Pos2) -> Teammate {
    let mut teammate = Teammate::join(&folder(editor));
    teammate.introduce("Bob (laptop)");
    move_to(editor, node, mine);
    teammate.apply(Edit::MoveNode {
        id: node,
        to: theirs,
    });
    editor.step_until("the conflict is found", |editor| {
        !conflicts(editor).is_empty()
    });
    teammate
}

/// One UiNode moved by two sessions at once is offered to settle, with both
/// positions and who else moved it.
#[test]
fn a_node_both_moved_is_offered_to_settle() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let (mine, theirs) = (Pos2::new(100.0, 0.0), Pos2::new(0.0, 100.0));
    both_move(&mut editor, node, mine, theirs);

    let [(_, Conflict::Field(conflict))] = &conflicts(&editor)[..] else {
        panic!("one conflict on a field expected: {:?}", conflicts(&editor));
    };
    assert_eq!(conflict.field, Field::NodePosition(node));
    assert_eq!(conflict.other, "Bob (laptop)");
    let kept = node_pos(&editor, node);
    assert_eq!(kept == mine, conflict.kept_mine);
    assert!(kept == mine || kept == theirs);
}

/// Using the other version gives the field the value the project did not
/// keep, in one undo step.
#[test]
fn using_the_other_version_gives_the_value_not_kept() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let (mine, theirs) = (Pos2::new(100.0, 0.0), Pos2::new(0.0, 100.0));
    both_move(&mut editor, node, mine, theirs);
    let (id, _) = conflicts(&editor)[0];
    let kept = node_pos(&editor, node);
    let other = if kept == mine { theirs } else { mine };

    editor.run_command(conflicts::UseOther { id }).unwrap();
    assert_eq!(node_pos(&editor, node), other);
    assert!(conflicts(&editor).is_empty());
    // Undoing "use mine" over a kept teammate's value leaves mine: see the
    // `TODO(Multi-User)` on `conflicts.use_other`.
    if kept == mine {
        undo(&mut editor);
        assert_eq!(node_pos(&editor, node), kept);
    }
}

/// Keeping settles it and changes nothing.
#[test]
fn keeping_settles_without_changing_anything() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    both_move(
        &mut editor,
        node,
        Pos2::new(100.0, 0.0),
        Pos2::new(0.0, 100.0),
    );
    let (id, _) = conflicts(&editor)[0];
    let kept = node_pos(&editor, node);

    editor.run_command(conflicts::Keep { id }).unwrap();
    assert!(conflicts(&editor).is_empty());
    assert_eq!(node_pos(&editor, node), kept);
}

/// A change made after seeing mine is no conflict, though it changes what I
/// changed: it was made knowing it.
#[test]
fn a_change_made_after_seeing_mine_is_no_conflict() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let mut teammate = Teammate::join(&folder(&editor));
    move_to(&mut editor, node, Pos2::new(100.0, 0.0));
    teammate.catch_up();
    let theirs = Pos2::new(0.0, 100.0);
    teammate.apply(Edit::MoveNode {
        id: node,
        to: theirs,
    });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, node) == theirs
    });
    assert!(conflicts(&editor).is_empty());
}

/// Two sessions changing different things at once is no conflict.
#[test]
fn different_fields_changed_at_once_are_no_conflict() {
    let mut editor = TestEditor::new();
    let mine = place(&mut editor, "generator.fs", Pos2::ZERO);
    let theirs = place(&mut editor, "generator.fs", Pos2::new(500.0, 0.0));
    let mut teammate = Teammate::join(&folder(&editor));
    move_to(&mut editor, mine, Pos2::new(100.0, 0.0));
    let to = Pos2::new(500.0, 100.0);
    teammate.apply(Edit::MoveNode { id: theirs, to });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, theirs) == to
    });
    assert!(conflicts(&editor).is_empty());
}

/// Both setting a field to the same value is no conflict: there is nothing
/// to choose.
#[test]
fn the_same_value_set_by_both_is_no_conflict() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let spare = place(&mut editor, "generator.fs", Pos2::new(500.0, 0.0));
    let mut teammate = Teammate::join(&folder(&editor));
    let to = Pos2::new(100.0, 100.0);
    move_to(&mut editor, node, to);
    teammate.apply(Edit::MoveNode { id: node, to });
    // Then a change of the teammate's alone, to tell once it is merged.
    let marker = Pos2::new(500.0, 900.0);
    teammate.apply(Edit::MoveNode {
        id: spare,
        to: marker,
    });
    editor.step_until("the teammate's changes are merged", |editor| {
        node_pos(editor, spare) == marker
    });
    assert!(conflicts(&editor).is_empty());
}

/// A slot value both sessions set is offered, and using the other one sets it.
#[test]
fn a_slot_value_both_set_is_offered_and_settled() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "float_then_image.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    editor
        .run_command(graph::SetSlotValue {
            holder: node.into(),
            slot: SlotId::new("amount").unwrap(),
            value: Some(Value::Number(NumberValue(0.25))),
        })
        .unwrap();
    editor.settle();
    teammate.apply(Edit::SetSlotValue {
        id: node.into(),
        input: input_id("amount"),
        value: Some(Value::Number(NumberValue(0.75))),
    });
    editor.step_until("the conflict is found", |editor| {
        !conflicts(editor).is_empty()
    });
    let (id, conflict) = field_conflict(&editor);
    assert_eq!(
        conflict.field,
        Field::SlotValue(node.into(), input_id("amount"))
    );

    editor.run_command(conflicts::UseOther { id }).unwrap();
    let value = editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .node
        .slot_values()[&input_id("amount")]
        .clone();
    let expected = if conflict.kept_mine { 0.75 } else { 0.25 };
    assert_eq!(value, Value::Number(NumberValue(expected)));
}

/// A scene both sessions renamed is offered, and using the other name
/// renames it.
#[test]
fn a_scene_both_renamed_is_offered_and_settled() {
    let mut editor = editor_on_disk();
    let scene = editor.document().authored_scenes().next().unwrap().0;
    let mut teammate = Teammate::join(&folder(&editor));
    editor
        .run_command(crate::command::commands::scene::Rename {
            scene,
            name: "Mine".to_owned(),
        })
        .unwrap();
    editor.settle();
    teammate.apply(Edit::RenameScene {
        id: scene,
        name: "Theirs".to_owned(),
    });
    editor.step_until("the conflict is found", |editor| {
        !conflicts(editor).is_empty()
    });
    let (id, conflict) = field_conflict(&editor);
    assert_eq!(conflict.field, Field::SceneName(scene));

    editor.run_command(conflicts::UseOther { id }).unwrap();
    let expected = if conflict.kept_mine { "Theirs" } else { "Mine" };
    assert_eq!(editor.document().scene(scene).unwrap().name(), expected);
}

/// Undoing a change I made over a teammate's brings back theirs, not what I
/// had before them.
#[test]
fn undoing_my_change_over_a_teammates_brings_back_theirs() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let theirs = Pos2::new(0.0, 100.0);
    teammate.apply(Edit::MoveNode {
        id: node,
        to: theirs,
    });
    editor.step_until("the teammate's move shows", |editor| {
        node_pos(editor, node) == theirs
    });

    move_to(&mut editor, node, Pos2::new(100.0, 0.0));
    undo(&mut editor);
    assert_eq!(node_pos(&editor, node), theirs);
}

/// A teammate missing a file while the machine that linked it is away has
/// it copied in once that machine opens the project again: nothing about
/// the copy needs remembering in between.
#[test]
fn a_missing_file_is_copied_in_once_its_linker_is_back() {
    let mut editor = TestEditor::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let asset = link(&mut editor, &elsewhere.path().join("clip.png"));
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.apply(Edit::SetMissing {
        asset,
        machine_id: "the teammate's machine".to_owned(),
        person: Some("Bob (laptop)".to_owned()),
    });

    let mut editor = editor.restart();
    editor.step_until("the file is copied in", |editor| is_stored(editor, asset));
}

fn heartbeats_of(folder: &Path, session: &str) -> usize {
    files_under(&folder.join(".coollab").join("sync").join(session))
        .into_iter()
        .filter(|file| {
            matches!(
                ProjectFile::parse(folder, file),
                Some(ProjectFile::Heartbeat { .. })
            )
        })
        .count()
}

/// Saving a project elsewhere ends its session in the folder it leaves: the
/// others there take it for gone at once.
#[test]
fn saving_elsewhere_says_goodbye_to_the_folder_left() {
    let mut editor = TestEditor::new();
    let saved = tempfile::tempdir().unwrap();
    let first = saved.path().join("first");
    editor
        .run_command(project::SaveAs {
            path: first.clone(),
        })
        .unwrap();
    let session = editor
        .projects()
        .current
        .as_ref()
        .unwrap()
        .session()
        .name()
        .to_owned();
    editor.step_until("a heartbeat is written", |_| {
        heartbeats_of(&first, &session) > 0
    });

    editor
        .run_command(project::SaveAs {
            path: saved.path().join("second"),
        })
        .unwrap();
    editor.step_until("the heartbeats left behind are gone", |_| {
        heartbeats_of(&first, &session) == 0
    });
}

/// One cell of a Switcher filled by two sessions at once: both clips are kept, the cell is offered
/// to settle, and settling it by default moves the clip it hides to the nearest free cell.
#[test]
fn a_cell_both_filled_is_offered_and_moved_by_default() {
    let mut editor = TestEditor::new();
    let (scene, layer) = super::switcher::add_switcher(&mut editor);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.introduce("Bob (laptop)");
    let columns = super::switcher::columns(&editor, scene);
    let cell = GridCell {
        layer,
        column: columns[1],
    };
    let mine = super::switcher::fill(&mut editor, scene, cell, "generator.fs");
    let theirs: NodeId = AuthoredIdMinter::new().unwrap().mint();
    let kind = scene_kind(&mut teammate.document, "generator.fs");
    teammate.apply(Edit::AddClip {
        id: theirs,
        scene,
        cell,
        kind,
    });
    editor.step_until("the conflict is found", |editor| {
        !conflicts(editor).is_empty()
    });

    let [(id, Conflict::Cell(conflict))] = &conflicts(&editor)[..] else {
        panic!("one conflict on a cell expected: {:?}", conflicts(&editor));
    };
    assert_eq!(conflict.cell, cell);
    assert_eq!(conflict.other, "Bob (laptop)");
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(
        (switcher.clips_in(cell).map(|(clip, _)| clip)).collect::<BTreeSet<_>>(),
        BTreeSet::from([mine, theirs])
    );
    let hidden = conflict.hidden;

    editor
        .run_command(conflicts::SettleCell {
            id: *id,
            settlement: CellSettlement::Move,
        })
        .unwrap();
    let switcher = editor.document().switcher(scene).unwrap();
    let moved = switcher.clips()[&hidden].cell;
    assert_eq!(moved.layer, layer);
    assert!([columns[0], columns[2]].contains(&moved.column));
    assert_eq!(switcher.clips_in(cell).count(), 1);
    assert!(conflicts(&editor).is_empty());
}

/// Two sessions each swapping the same clip with another at once: the clips it swapped with both
/// land in its old cell, which is offered to settle beside the clip's own cell.
#[test]
fn two_swaps_at_once_leave_two_clips_in_one_cell() {
    let mut editor = TestEditor::new();
    let (scene, layer) = super::switcher::add_switcher(&mut editor);
    let columns = super::switcher::columns(&editor, scene);
    let cell = |column| GridCell { layer, column };
    let [first, second, third] = [0, 1, 2].map(|index| {
        super::switcher::fill(&mut editor, scene, cell(columns[index]), "generator.fs")
    });
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.introduce("Bob (laptop)");

    let swap = switcher::MoveClip {
        clip: first,
        to: cell(columns[1]),
    };
    editor.run_command(swap).unwrap();
    editor.settle();
    teammate.apply(Edit::MoveClip {
        id: first,
        to: cell(columns[2]),
    });
    teammate.apply(Edit::MoveClip {
        id: third,
        to: cell(columns[0]),
    });
    editor.step_until("the conflict is found", |editor| {
        !conflicts(editor).is_empty()
    });

    // The clip both moved is a conflict on its cell, the two it was swapped with one on the cell
    // they share.
    let [(_, Conflict::Field(moved)), (_, Conflict::Cell(shared))] = &conflicts(&editor)[..] else {
        panic!(
            "a conflict on a field and one on a cell expected: {:?}",
            conflicts(&editor)
        );
    };
    assert_eq!(moved.field, Field::ClipCell(first));
    assert_eq!(shared.cell, cell(columns[0]));
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(
        (switcher.clips_in(cell(columns[0])).map(|(clip, _)| clip)).collect::<BTreeSet<_>>(),
        BTreeSet::from([second, third])
    );
}

/// The one conflict not settled yet, on a clip left in no cell, once it is found.
fn orphan_conflict(editor: &mut TestEditor) -> (u64, OrphanConflict) {
    editor.step_until("the conflict is found", |editor| {
        !conflicts(editor).is_empty()
    });
    let [(id, Conflict::Orphan(conflict))] = &conflicts(editor)[..] else {
        panic!(
            "one conflict on an orphaned clip expected: {:?}",
            conflicts(editor)
        );
    };
    (*id, conflict.clone())
}

fn settle_orphan(editor: &mut TestEditor, id: u64, settlement: OrphanSettlement) {
    editor
        .run_command(conflicts::SettleOrphan { id, settlement })
        .unwrap();
    assert!(conflicts(editor).is_empty());
}

/// Whether the grid of the Switcher `scene` shows `clip`.
fn is_shown(editor: &TestEditor, scene: SceneId, clip: NodeId) -> bool {
    let switcher = editor.document().switcher(scene).unwrap();
    (switcher.clips().get(&clip)).is_some_and(|projected| {
        switcher.has_cell(projected.cell) && switcher.clip_shown_in(projected.cell) == Some(clip)
    })
}

/// A clip added to a layer a teammate removed at once shows in no cell: it is offered to settle,
/// and moving it puts it in a free cell of another layer, undone in one step.
#[test]
fn a_clip_in_a_layer_removed_meanwhile_is_offered_and_moved() {
    let mut editor = TestEditor::new();
    let (scene, layer) = super::switcher::add_switcher(&mut editor);
    let answer = editor.run_command_json(switcher::AddLayer { scene, name: None });
    let other_layer: LayerId = serde_json::from_value(answer["layer"].clone()).unwrap();
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    teammate.introduce("Bob (laptop)");
    let column = super::switcher::columns(&editor, scene)[1];
    let clip = super::switcher::fill(
        &mut editor,
        scene,
        GridCell { layer, column },
        "generator.fs",
    );
    teammate.apply(Edit::RemoveLayer(layer));

    let (id, conflict) = orphan_conflict(&mut editor);
    assert_eq!((conflict.scene, conflict.clip), (scene, clip));
    assert_eq!(conflict.other, "Bob (laptop)");
    assert!(!is_shown(&editor, scene, clip));

    settle_orphan(&mut editor, id, OrphanSettlement::Move);
    assert!(is_shown(&editor, scene, clip));
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(
        switcher.clips()[&clip].cell,
        GridCell {
            layer: other_layer,
            column
        }
    );

    undo(&mut editor);
    assert!(!is_shown(&editor, scene, clip));
    assert!(
        editor
            .document()
            .switcher(scene)
            .unwrap()
            .clips()
            .contains_key(&clip)
    );
}

/// A clip added to a column a teammate removed at once is moved to a free cell of its own layer.
#[test]
fn a_clip_in_a_column_removed_meanwhile_is_moved_within_its_layer() {
    let mut editor = TestEditor::new();
    let (scene, layer) = super::switcher::add_switcher(&mut editor);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let column = super::switcher::columns(&editor, scene)[1];
    let clip = super::switcher::fill(
        &mut editor,
        scene,
        GridCell { layer, column },
        "generator.fs",
    );
    teammate.apply(Edit::RemoveGridColumn { scene, id: column });

    let (id, _) = orphan_conflict(&mut editor);
    settle_orphan(&mut editor, id, OrphanSettlement::Move);
    assert!(is_shown(&editor, scene, clip));
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(switcher.clips()[&clip].cell.layer, layer);
}

/// Removing a clip left in no cell takes it out of the project, undone in one step.
#[test]
fn a_clip_in_a_column_removed_meanwhile_is_removed() {
    let mut editor = TestEditor::new();
    let (scene, layer) = super::switcher::add_switcher(&mut editor);
    editor.settle();
    let mut teammate = Teammate::join(&folder(&editor));
    let column = super::switcher::columns(&editor, scene)[1];
    let clip = super::switcher::fill(
        &mut editor,
        scene,
        GridCell { layer, column },
        "generator.fs",
    );
    teammate.apply(Edit::RemoveGridColumn { scene, id: column });

    let (id, _) = orphan_conflict(&mut editor);
    settle_orphan(&mut editor, id, OrphanSettlement::Remove);
    assert!(
        !editor
            .document()
            .switcher(scene)
            .unwrap()
            .clips()
            .contains_key(&clip)
    );

    undo(&mut editor);
    assert!(
        editor
            .document()
            .switcher(scene)
            .unwrap()
            .clips()
            .contains_key(&clip)
    );
}

/// Two sessions each adding a column at once: the merged Switcher has both new columns, after
/// the ones both had, and no other.
#[test]
fn columns_both_added_are_both_kept_and_no_other() {
    let mut editor = TestEditor::new();
    let (scene, _) = super::switcher::add_switcher(&mut editor);
    editor.settle();
    let before = super::switcher::columns(&editor, scene);
    let mut teammate = Teammate::join(&folder(&editor));
    let answer = editor.run_command_json(switcher::AddColumn { scene, name: None });
    let mine: GridColumnId = serde_json::from_value(answer["column"].clone()).unwrap();
    let theirs: GridColumnId = AuthoredIdMinter::new().unwrap().mint();
    // At the order the command gives: the two columns tie, and sit by their ids.
    let order = (teammate.document.switcher(scene).unwrap()).order_after_last_column();
    teammate.apply(Edit::AddGridColumn {
        scene,
        id: theirs,
        name: None,
        order,
    });
    editor.step_until("the teammate's column shows", |editor| {
        super::switcher::columns(editor, scene).contains(&theirs)
    });

    let after = super::switcher::columns(&editor, scene);
    assert_eq!(after.len(), before.len() + 2, "{after:?}");
    assert_eq!(after[..before.len()], before);
    assert!(after.contains(&mine));
}
