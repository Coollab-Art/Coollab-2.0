//! The canvas's keys and commands while a Switcher is shown: none acts on its grid, nor reports
//! an error or a refusal the user did not ask for; Delete removes what the grid selects.

use super::switcher::{add_switcher, columns, fill};
use super::switcher_grid::grid_selection;
use super::{click_label, place};
use crate::command::commands::canvas::{Focus, FocusTarget, Select};
use crate::command::commands::graph::{AddNode, Copy, Cut, Duplicate, MoveNodesBy, Paste};
use crate::command::{Command, CommandCompletion, Refusal};
use crate::document::test_support::entry_id;
use crate::document::{GridCell, NodeId, SceneId};
use crate::node_graph::GridSelection;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use coollab_formats::LayerId;
use egui::{Key, Modifiers, Pos2, Vec2};

/// A Switcher shown, a clip filled in its first cell and selected, and the text of a graph's
/// UiNode to paste.
fn switcher_with_a_selected_clip(editor: &mut TestEditor) -> (SceneId, LayerId, NodeId, String) {
    editor.add_blank_graph_scene();
    let generator = place(editor, "generator.fs", Pos2::ZERO);
    let text = editor.portable_text([generator].into());
    let (scene, layer) = add_switcher(editor);
    let cell = GridCell {
        layer,
        column: columns(editor, scene)[0],
    };
    let clip = fill(editor, scene, cell, "generator.fs");
    editor
        .run_command(Select {
            nodes: [clip].into(),
            wires: Default::default(),
        })
        .unwrap();
    assert_eq!(editor.shown_scene(), scene);
    (scene, layer, clip, text)
}

/// The refusal `command` meets, if it is refused.
fn refusal(editor: &mut TestEditor, command: impl Command + 'static) -> Option<Refusal> {
    match editor.try_run_command(command) {
        Ok(CommandCompletion::Unavailable { refusal, .. }) => Some(refusal),
        Ok(_) => None,
        Err(error) => panic!("refused with an error: {error}"),
    }
}

/// Copy, cut, paste, duplicate, focus and the arrows do nothing on a Switcher's grid, and say
/// nothing: its clips are no UiNodes of a canvas.
#[test]
fn canvas_keys_do_nothing_on_a_switcher() {
    let mut editor = TestEditor::new();
    let (scene, _, clip, text) = switcher_with_a_selected_clip(&mut editor);
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::D);
    editor.ui().event(egui::Event::Copy);
    editor.ui().event(egui::Event::Cut);
    editor.ui().event(egui::Event::Paste(text));
    for key in [Key::F, Key::Home, Key::ArrowRight] {
        editor.ui().key_press(key);
    }
    editor.settle();
    assert!(editor.notices().is_empty(), "{:?}", editor.notices());
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(switcher.clips().keys().copied().collect::<Vec<_>>(), [clip]);
    assert_eq!(grid_selection(&editor), Some(GridSelection::Clip(clip)));
}

/// The graph commands refuse a clip, and a Switcher to put UiNodes in, rather than fail.
#[test]
fn graph_commands_refuse_a_switcher() {
    let mut editor = TestEditor::new();
    let (scene, _, clip, text) = switcher_with_a_selected_clip(&mut editor);
    let nodes = || [clip].into();
    assert!(refusal(&mut editor, Copy { nodes: nodes() }).is_some());
    assert!(refusal(&mut editor, Cut { nodes: nodes() }).is_some());
    let duplicate = Duplicate {
        nodes: Some(nodes()),
    };
    assert!(refusal(&mut editor, duplicate).is_some());
    let nudge = MoveNodesBy {
        nodes: nodes(),
        delta: Vec2::X,
    };
    assert!(refusal(&mut editor, nudge).is_some());
    let at = Pos2::ZERO;
    assert!(refusal(&mut editor, Paste { scene, at, text }).is_some());
    let add = AddNode {
        placing: entry_id("generator.fs").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: at,
        },
        input: None,
    };
    assert!(refusal(&mut editor, add).is_some());
    let switcher = editor.document().switcher(scene).unwrap();
    assert_eq!(switcher.clips().len(), 1);
}

/// "Show me where" on a clip selects it, its Focus having nothing to do on a grid.
#[test]
fn showing_a_clip_selects_it_silently() {
    let mut editor = TestEditor::new();
    let (_, layer, clip, _) = switcher_with_a_selected_clip(&mut editor);
    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: Default::default(),
        })
        .unwrap();
    editor
        .run_command(Select {
            nodes: [clip].into(),
            wires: Default::default(),
        })
        .unwrap();
    let focus = Focus {
        target: FocusTarget::Nodes(vec![clip]),
    };
    assert_eq!(refusal(&mut editor, focus), Some(Refusal::NothingToDo));
    assert_eq!(grid_selection(&editor), Some(GridSelection::Clip(clip)));
    // A layer's placement, its blend, shows its layer.
    let blend = (editor.document())
        .owned_at(layer, &coollab_formats::blend_input())
        .unwrap();
    editor
        .run_command(Select {
            nodes: [blend].into(),
            wires: Default::default(),
        })
        .unwrap();
    assert_eq!(grid_selection(&editor), Some(GridSelection::Layer(layer)));
}

/// Delete removes the clip the grid selects, then the layer.
#[test]
fn delete_removes_what_the_grid_selects() {
    let mut editor = TestEditor::new();
    let (scene, layer, _, _) = switcher_with_a_selected_clip(&mut editor);
    editor.ui().key_press(Key::Delete);
    editor.settle();
    let switcher = editor.document().switcher(scene).unwrap();
    assert!(switcher.clips().is_empty());

    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: Default::default(),
        })
        .unwrap();
    editor.ui().key_press(Key::Delete);
    editor.settle();
    assert!(
        editor.document().contains(layer),
        "nothing selected, nothing removed"
    );
    let name = editor.document().name_of(layer).unwrap();
    click_label(&mut editor, &name);
    assert_eq!(grid_selection(&editor), Some(GridSelection::Layer(layer)));
    editor.ui().key_press(Key::Delete);
    editor.settle();
    assert!(!editor.document().contains(layer));
}
