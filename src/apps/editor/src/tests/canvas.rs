//! What a gesture on the canvas becomes: the command the editor turns its
//! event into, and the undo entry that command lands in.

use super::{
    add_intrinsic, click_at, click_label, connect, double_click_at, drag_in_one_frame,
    generator_into_post, is_shown, node_pos, nodes, on_screen, place, render_output,
    rendered_ui_node, undo, wire_on_screen, wires,
};
use crate::command::commands::canvas::Select;
use crate::command::commands::graph::ConnectToOutput;
use crate::command::commands::preview::ShowOutput;
use crate::command::{CommandCompletion, Refusal};
use crate::document::NodeId;
use crate::document::output_ui_nodes;
use crate::document::test_support::wire;
use crate::test_harness::TestEditor;
use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::Queryable;

/// One undo puts a dragged UiNode back where the drag began, and the next
/// drag is an entry of its own.
#[test]
fn a_drag_is_one_undo_entry_that_the_release_closes() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let start = node_pos(&editor, node);

    let grab = editor.header_on_screen(node);
    drag_in_one_frame(
        &mut editor,
        grab,
        grab + Vec2::new(60.0, 40.0),
        Modifiers::NONE,
    );
    let after_first = node_pos(&editor, node);
    assert_ne!(after_first, start);
    let grab = editor.header_on_screen(node);
    drag_in_one_frame(
        &mut editor,
        grab,
        grab + Vec2::new(30.0, 0.0),
        Modifiers::NONE,
    );

    undo(&mut editor);
    assert_eq!(node_pos(&editor, node), after_first);
    undo(&mut editor);
    assert_eq!(node_pos(&editor, node), start);
}

/// A drag sends a move every frame; the log has one line for all of them.
#[test]
fn a_drag_is_one_line_in_the_log() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let grab = editor.header_on_screen(node);
    drag_in_one_frame(
        &mut editor,
        grab,
        grab + Vec2::new(60.0, 40.0),
        Modifiers::NONE,
    );
    // The next command ends the gesture, which writes its line.
    undo(&mut editor);

    let log = editor.log();
    let moves: Vec<&str> = log.lines().filter(|line| line.contains("Move")).collect();
    assert_eq!(moves.len(), 1, "{log}");
    assert!(moves[0].contains("ui:"), "{log}");
}

#[test]
fn a_wire_dropped_on_empty_canvas_is_completed_by_the_node_picked() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-300.0, -50.0));
    let pin = editor.node_graph().canvas.layout().nodes[&generator].outputs[0]
        .rect
        .center();
    let from = on_screen(&editor, pin);
    drag_in_one_frame(
        &mut editor,
        from,
        from + Vec2::new(250.0, 0.0),
        Modifiers::NONE,
    );

    click_label(&mut editor, "post");

    let added = nodes(&editor)
        .into_iter()
        .find(|node| *node != generator)
        .expect("a node was added");
    assert_eq!(
        wires(&editor),
        [wire(generator, added, "input_image")].into()
    );
}

#[test]
fn a_node_inserted_by_double_clicking_a_wire_goes_with_one_undo() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (generator, post) = generator_into_post(&mut editor);
    let wire_before = wire(generator, post, "input_image");

    let on_wire = wire_on_screen(&editor, wire_before);
    double_click_at(&mut editor, on_wire);
    click_label(&mut editor, "float_then_image");
    assert_eq!(nodes(&editor).len(), 3);
    assert!(!wires(&editor).contains(&wire_before));

    undo(&mut editor);
    assert_eq!(nodes(&editor), [generator, post].into());
    assert_eq!(wires(&editor), [wire_before].into());
}

/// Double-clicking a UiNode wires it into the scene's output, replacing
/// what fed it, in one undo entry.
#[test]
fn a_double_clicked_node_is_wired_into_the_scene_output() {
    let mut editor = TestEditor::new();
    let output = output_ui_nodes(editor.shown_graph())[0].node;
    let generator = place(&mut editor, "generator.fs", Pos2::new(-400.0, 200.0));
    let wires_before = wires(&editor);

    let header = editor.header_on_screen(generator);
    double_click_at(&mut editor, header);
    assert_eq!(fed_from(&editor, output), [generator]);

    undo(&mut editor);
    assert_eq!(wires(&editor), wires_before);
}

/// Of a scene's Outputs, the one the preview shows takes the wire, though
/// the scene lists another first.
#[test]
fn a_node_is_wired_into_the_output_the_preview_shows() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    let first = add_intrinsic(&mut editor, scene, "output.image", Pos2::new(400.0, 0.0));
    let second = add_intrinsic(&mut editor, scene, "output.image", Pos2::new(400.0, 200.0));
    let generator = place(&mut editor, "generator.fs", Pos2::new(-400.0, 0.0));
    let picked = (output_ui_nodes(editor.shown_graph()).into_iter())
        .find(|output| output.node == second)
        .expect("the second Output is in the scene");
    assert_ne!(output_ui_nodes(editor.shown_graph())[0].node, second);
    editor
        .run_command(ShowOutput { output: picked.id })
        .unwrap();

    editor
        .run_command(ConnectToOutput {
            node: Some(generator),
        })
        .unwrap();
    assert_eq!(fed_from(&editor, second), [generator]);
    assert!(fed_from(&editor, first).is_empty());
}

/// Double-clicking an Output UiNode does nothing, and says nothing.
#[test]
fn an_output_node_is_not_wired_into_an_output() {
    let mut editor = TestEditor::new();
    let output = output_ui_nodes(editor.shown_graph())[0].node;
    let outcome = editor.try_run_command(ConnectToOutput { node: Some(output) });
    assert!(matches!(
        outcome,
        Ok(CommandCompletion::Unavailable {
            refusal: Refusal::NothingToDo,
            ..
        })
    ));
}

/// The UiNodes wired into the Output UiNode `output`.
fn fed_from(editor: &TestEditor, output: NodeId) -> Vec<NodeId> {
    (wires(editor).into_iter())
        .filter(|wire| wire.to.node == output)
        .map(|wire| wire.from.node)
        .collect()
}

/// Cutting the middle of a chain reconnects its ends, and undo restores it.
#[test]
fn a_cut_through_a_node_deletes_it_and_reconnects_the_chain() {
    let mut editor = TestEditor::new();
    let generator = place(&mut editor, "generator.fs", Pos2::new(-400.0, -50.0));
    let middle = place(&mut editor, "post.fs", Pos2::new(-100.0, -50.0));
    let last = place(&mut editor, "post.fs", Pos2::new(200.0, -50.0));
    connect(&mut editor, generator, middle, "input_image");
    connect(&mut editor, middle, last, "input_image");

    let rect = editor.node_graph().canvas.layout().nodes[&middle].rect;
    let above = on_screen(&editor, rect.center_top() - Vec2::new(0.0, 30.0));
    let below = on_screen(&editor, rect.center_bottom() + Vec2::new(0.0, 30.0));
    drag_in_one_frame(&mut editor, above, below, Modifiers::COMMAND);

    assert!(!nodes(&editor).contains(&middle));
    assert_eq!(
        wires(&editor),
        [wire(generator, last, "input_image")].into()
    );
    undo(&mut editor);
    assert!(nodes(&editor).contains(&middle));
    assert_eq!(wires(&editor).len(), 2);
}

/// Held down, an arrow key repeats: every repeat moves the UiNode, and the
/// release closes the entry they share.
#[test]
fn holding_an_arrow_key_nudges_in_one_undo_entry() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::ZERO);
    let start = node_pos(&editor, node);

    for repeat in [false, true, true] {
        editor.ui().event(egui::Event::Key {
            key: Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: Modifiers::NONE,
        });
    }
    editor.ui().key_up(Key::ArrowRight);
    editor.settle();
    assert!(node_pos(&editor, node).x > start.x);

    undo(&mut editor);
    assert_eq!(node_pos(&editor, node), start);
    assert!(
        editor.history().can_undo(),
        "the node itself is still there"
    );
}

/// The preview does not follow the selection: a click on another UiNode
/// selects it, and the preview stays on the scene's Output.
#[test]
fn the_preview_does_not_follow_the_node_clicked() {
    let mut editor = TestEditor::new();
    let (generator, _) = generator_into_post(&mut editor);
    render_output(&mut editor);
    let output = rendered_ui_node(&editor);
    assert!(output.is_some(), "the scene has an Output");

    let header = editor.header_on_screen(generator);
    click_at(&mut editor, header, PointerButton::Primary);
    assert!(
        editor
            .node_graph()
            .canvas
            .selection()
            .nodes
            .contains(&generator)
    );
    assert_eq!(rendered_ui_node(&editor), output);
}

/// Where `node`'s title is on screen. AccessKit reports a widget on the
/// canvas's transformed layer in that layer's own space, which is graph space.
fn title_on_screen(editor: &TestEditor, node: NodeId) -> Pos2 {
    let header = editor.node_graph().canvas.layout().nodes[&node].header;
    let title = editor
        .ui()
        .query_all_by_role(Role::Label)
        .map(|label| label.rect().center())
        .find(|center| header.contains(*center))
        .expect("the header has its title");
    on_screen(editor, title)
}

/// The title takes no click of its own: a click on it selects its UiNode.
#[test]
fn a_click_on_a_node_s_title_selects_it() {
    let mut editor = TestEditor::new();
    let (generator, _) = generator_into_post(&mut editor);
    let title = title_on_screen(&editor, generator);
    click_at(&mut editor, title, PointerButton::Primary);
    assert!(
        editor
            .node_graph()
            .canvas
            .selection()
            .nodes
            .contains(&generator)
    );
}

/// A secondary click on a UiNode, its title included, opens its menu.
#[test]
fn a_right_click_on_a_node_s_title_opens_its_menu() {
    let mut editor = TestEditor::new();
    let scene = editor.add_blank_graph_scene();
    let value = add_intrinsic(&mut editor, scene, "value.number", Pos2::ZERO);
    let title = title_on_screen(&editor, value);
    click_at(&mut editor, title, PointerButton::Secondary);
    assert!(is_shown(&editor, "Convert to input"));
}

/// A secondary click on empty canvas opens the nodes menu, and the UiNode
/// picked lands there.
#[test]
fn a_right_click_on_empty_canvas_places_the_node_picked() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let at = on_screen(&editor, Pos2::ZERO);
    click_at(&mut editor, at, PointerButton::Secondary);
    click_label(&mut editor, "generator");
    assert_eq!(nodes(&editor).len(), 1);
}

#[test]
fn a_right_click_on_a_wire_deletes_it() {
    let mut editor = TestEditor::new();
    let (generator, post) = generator_into_post(&mut editor);
    let wire = wire(generator, post, "input_image");
    let on_wire = wire_on_screen(&editor, wire);
    click_at(&mut editor, on_wire, PointerButton::Secondary);
    assert!(wires(&editor).is_empty());
}

/// A click selects the wire, and Delete removes it, as it does a UiNode.
#[test]
fn delete_removes_the_selected_wire() {
    let mut editor = TestEditor::new();
    let (generator, post) = generator_into_post(&mut editor);
    let wire = wire(generator, post, "input_image");
    let on_wire = wire_on_screen(&editor, wire);
    click_at(&mut editor, on_wire, PointerButton::Primary);
    assert!(editor.node_graph().canvas.selection().contains_wire(wire));

    editor.ui().key_press(Key::Delete);
    editor.settle();
    assert!(wires(&editor).is_empty());
}

/// Keys acting on the editor are left to a dialog while it is open: an
/// arrow key moves nothing behind it, Home frames nothing, A opens no menu.
#[test]
fn editor_keys_do_nothing_behind_a_dialog() {
    let mut editor = TestEditor::new();
    let node = place(&mut editor, "generator.fs", Pos2::new(5000.0, 5000.0));
    let start = node_pos(&editor, node);
    let center = editor.node_graph().canvas.view.center;
    // The Inspector names the node placed: only a menu would add more.
    let named = |editor: &TestEditor| editor.ui().query_all_by_label("generator").count();
    let named_before = named(&editor);
    editor.ui().key_press_modifiers(Modifiers::COMMAND, Key::E);
    editor.settle();

    editor.ui().key_press(Key::ArrowRight);
    editor.ui().key_press(Key::Home);
    editor.ui().key_press(Key::A);
    editor.settle();
    assert_eq!(node_pos(&editor, node), start);
    assert_eq!(editor.node_graph().canvas.view.center, center);
    assert_eq!(named(&editor), named_before, "the nodes menu opened");
}

/// F with nothing selected shows the whole graph rather than doing nothing.
#[test]
fn f_with_nothing_selected_focuses_the_whole_graph() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    place(&mut editor, "generator.fs", Pos2::new(5000.0, 5000.0));
    editor
        .run_command(Select {
            nodes: Default::default(),
            wires: Default::default(),
        })
        .unwrap();
    assert!(editor.node_graph().canvas.view.center.x < 1000.0);

    editor.ui().key_press(Key::F);
    editor.settle();
    let center = editor.node_graph().canvas.view.center;
    assert!(center.x > 4900.0 && center.y > 4900.0, "view at {center:?}");
}
