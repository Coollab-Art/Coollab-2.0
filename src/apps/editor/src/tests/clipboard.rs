//! Copy, cut, paste and duplicate: the nodes land under new ids with the
//! wires between them, here or in another project, in one undo step.

use super::{connect, place, shown_scene, undo, wires};
use crate::command::commands::{graph, project};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::NodeId;
use crate::test_harness::TestEditor;
use egui::Pos2;
use egui_noodle::Wire;
use std::collections::BTreeSet;

fn text_of(editor: &mut TestEditor, nodes: &[NodeId]) -> String {
    let completion = editor
        .run_command(graph::PortableNodes {
            nodes: nodes.iter().copied().collect(),
        })
        .unwrap();
    let CommandCompletion::Done(CommandOutput::Json(serde_json::Value::String(text))) = completion
    else {
        panic!("expected the text, got {completion:?}");
    };
    text
}

fn paste(editor: &mut TestEditor, text: &str, at: Pos2) -> CommandCompletion {
    let scene = shown_scene(editor);
    editor
        .run_command(graph::Paste {
            scene,
            at,
            text: text.to_owned(),
        })
        .unwrap()
}

fn all_nodes(editor: &TestEditor) -> BTreeSet<NodeId> {
    editor.document().nodes().map(|(id, _)| id).collect()
}

fn selection(editor: &TestEditor) -> BTreeSet<NodeId> {
    editor.node_graph().canvas.selection().nodes.clone()
}

/// A generator feeding a post-process.
fn chain(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let generator = place(editor, "generator.fs", Pos2::ZERO);
    let post = place(editor, "post.fs", Pos2::new(300.0, 0.0));
    connect(editor, generator, post, "inputImage");
    (generator, post)
}

#[test]
fn pasted_nodes_come_back_under_new_ids_with_their_wires() {
    let mut editor = TestEditor::new();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);
    let before = all_nodes(&editor);

    paste(&mut editor, &text, Pos2::new(1000.0, 500.0));
    let pasted: BTreeSet<NodeId> = all_nodes(&editor).difference(&before).copied().collect();
    assert_eq!(pasted.len(), 2);
    assert_eq!(selection(&editor), pasted);
    assert_eq!(wires(&editor).len(), 2);
    let top_left = pasted
        .iter()
        .map(|id| editor.document().node(*id).unwrap().pos)
        .reduce(|a, b| a.min(b))
        .unwrap();
    assert_eq!(top_left, Pos2::new(1000.0, 500.0));

    undo(&mut editor);
    assert_eq!(all_nodes(&editor), before);
}

/// The clipboard carries the library copies the nodes run.
#[test]
fn nodes_paste_into_another_project() {
    let mut editor = TestEditor::new();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);

    editor.run_command(project::New).unwrap();
    paste(&mut editor, &text, Pos2::ZERO);
    assert_eq!(editor.document().nodes().count(), 2);
    assert_eq!(editor.document().isfs().count(), 2);
    assert!(
        editor
            .document()
            .nodes()
            .all(|(_, node)| !node.payload.input_pins().is_empty()
                || node.payload.image_output().is_some())
    );
}

#[test]
fn cut_removes_the_nodes_and_a_paste_brings_them_back() {
    let mut editor = TestEditor::new();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);
    editor
        .run_command(graph::Cut {
            nodes: [generator, post].into(),
        })
        .unwrap();
    assert_eq!(editor.document().nodes().count(), 0);

    paste(&mut editor, &text, Pos2::ZERO);
    assert_eq!(editor.document().nodes().count(), 2);
    assert_eq!(wires(&editor).len(), 1);
}

#[test]
fn text_that_is_not_coollab_nodes_is_refused() {
    let mut editor = TestEditor::new();
    let scene = shown_scene(&editor);
    let refused = editor.run_command(graph::Paste {
        scene,
        at: Pos2::ZERO,
        text: "hello".to_owned(),
    });
    assert_eq!(refused.unwrap_err().kind(), utils::ErrorKind::User);
}

/// What fed the originals from outside the selection feeds the copies.
#[test]
fn a_duplicate_is_fed_like_its_original() {
    let mut editor = TestEditor::new();
    let (generator, post) = chain(&mut editor);
    let after = place(&mut editor, "post.fs", Pos2::new(600.0, 0.0));
    connect(&mut editor, post, after, "inputImage");
    let before = all_nodes(&editor);

    editor
        .run_command(graph::Duplicate {
            nodes: Some([post, after].into()),
        })
        .unwrap();
    let copies: BTreeSet<NodeId> = all_nodes(&editor).difference(&before).copied().collect();
    assert_eq!(copies.len(), 2);
    // The originals sit at y = 0, so the copies below them sit lower.
    for copy in &copies {
        assert!(editor.document().node(*copy).unwrap().pos.y > 0.0);
    }
    let wired = wires(&editor);
    let into_copies = wired.iter().filter(|wire| copies.contains(&wire.to.node));
    let (from_generator, from_copies): (Vec<&Wire<NodeId>>, Vec<_>) =
        into_copies.partition(|wire| wire.from.node == generator);
    assert_eq!(
        from_generator.len(),
        1,
        "the copy of post is fed by the generator"
    );
    assert_eq!(from_copies.len(), 1, "the copies are wired together");
    assert!(copies.contains(&from_copies[0].from.node));

    undo(&mut editor);
    assert_eq!(all_nodes(&editor), before);
}

/// Ctrl+V on the canvas pastes what the event carries.
#[test]
fn a_paste_event_pastes_on_the_canvas() {
    let mut editor = TestEditor::new();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);
    editor.ui().event(egui::Event::Paste(text));
    editor.settle();
    assert_eq!(editor.document().nodes().count(), 4);
}

/// Ctrl+D duplicates the selection below its drawn box, not overlapping it.
#[test]
fn ctrl_d_duplicates_the_selection_below_itself() {
    let mut editor = TestEditor::new();
    let original = place(&mut editor, "generator.fs", Pos2::ZERO);
    editor.settle();
    let bottom = editor.node_graph().canvas.layout().nodes[&original]
        .rect
        .bottom();

    editor
        .ui()
        .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
    editor.settle();
    let copies: Vec<NodeId> = selection(&editor).into_iter().collect();
    assert_eq!(copies.len(), 1);
    assert_ne!(copies[0], original);
    assert!(editor.document().node(copies[0]).unwrap().pos.y > bottom);
}

/// A pasted image comes with its file, into another project too.
#[test]
fn an_image_pasted_into_another_project_brings_its_file() {
    let mut editor = TestEditor::new();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("red.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&path)
        .unwrap();
    let scene = shown_scene(&editor);
    editor
        .run_command(project::Import {
            paths: vec![path.clone()],
            large_files: None,
            place_at: Some(crate::project::PlaceAt {
                scene,
                at: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let node = all_nodes(&editor).into_iter().next().unwrap();
    let text = text_of(&mut editor, &[node]);
    drop(picked);

    editor.run_command(project::New).unwrap();
    paste(&mut editor, &text, Pos2::ZERO);
    editor.settle();
    let pasted = all_nodes(&editor).into_iter().next().unwrap();
    assert_eq!(
        super::library_copies::render(&mut editor, pasted)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}
