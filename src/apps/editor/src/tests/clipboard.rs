//! Copy, cut, paste and duplicate: the UiNodes land under new ids with the
//! wires between them, here or in another project, in one undo step.

use super::{
    add_intrinsic, all_nodes, connect, nodes, place, redo, reload_entries,
    reload_library_file_with_vertex_shader, selection, undo, wires,
};
use crate::command::commands::{graph, project};
use crate::document::test_support::{DISK_BRICK, brick_entry, entry_id};
use crate::document::{NodeId, input_id, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use coollab_formats::GRAPH_UI_NODE_PIN;
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use slots::{Conversion, Fit, ResolutionSource, Rounding, WireReading};
use std::collections::BTreeSet;

fn text_of(editor: &mut TestEditor, nodes: &[NodeId]) -> String {
    editor.portable_text(nodes.iter().copied().collect())
}

fn paste(editor: &mut TestEditor, text: &str, at: Pos2) {
    let scene = editor.shown_scene();
    editor
        .run_command(graph::Paste {
            scene,
            at,
            text: text.to_owned(),
        })
        .unwrap();
}

/// A generator feeding a post-process.
fn chain(editor: &mut TestEditor) -> (NodeId, NodeId) {
    let generator = place(editor, "generator.fs", Pos2::ZERO);
    let post = place(editor, "post.fs", Pos2::new(300.0, 0.0));
    connect(editor, generator, post, "input_image");
    (generator, post)
}

#[test]
fn pasted_nodes_come_back_under_new_ids_with_their_wires() {
    let mut editor = TestEditor::new();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);
    let before = nodes(&editor);
    let all_before = all_nodes(&editor);

    paste(&mut editor, &text, Pos2::new(1000.0, 500.0));
    let pasted: BTreeSet<NodeId> = nodes(&editor).difference(&before).copied().collect();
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
    assert_eq!(all_nodes(&editor), all_before);
}

/// The clipboard carries the scenes the UiNodes run.
#[test]
fn nodes_paste_into_another_project() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);

    editor.run_command(project::New).unwrap();
    editor.add_blank_graph_scene();
    paste(&mut editor, &text, Pos2::ZERO);
    assert_eq!(editor.shown_graph().nodes().count(), 2);
    assert_eq!(editor.document().isfs().count(), 2);
    assert!(editor.document().nodes().all(|(_, node)| {
        node.payload.scene_inputs().next().is_some()
            || node
                .payload
                .interface()
                .is_some_and(|interface| !interface.outputs.is_empty())
    }));
}

/// A Brick pasted into another project brings what it depends on, its copy there resolving its
/// default function to the Disk pasted with it.
#[test]
fn a_brick_pasted_into_another_project_brings_its_default() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let text = text_of(&mut editor, &[outline]);

    editor.run_command(project::New).unwrap();
    editor.add_blank_graph_scene();
    paste(&mut editor, &text, Pos2::ZERO);
    let (_, pasted) = editor.shown_graph().nodes().next().unwrap();
    let outline = pasted.payload.scene().unwrap();
    let document = editor.document();
    let disk = document.dependencies(outline).unwrap().default_functions
        [&entry_id("Bricks/Disk.clbbrick")];
    assert!(document.interface(disk).is_some());
    assert!(document.interface(outline).is_some());
}

/// An Outline pasted into a project whose Outline resolves its default to another version of
/// the Disk is a copy of its own, resolving it to the Disk pasted with it: one of the same origin
/// alone runs something else.
#[test]
fn a_brick_pasted_beside_one_of_another_default_keeps_its_own() {
    let mut editor = TestEditor::new();
    let outline = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let text = text_of(&mut editor, &[outline]);
    let default_of = |editor: &TestEditor, node: NodeId| {
        let document = editor.document();
        let outline = document.node(node).unwrap().payload.scene().unwrap();
        let disk = document.dependencies(outline).unwrap().default_functions
            [&entry_id("Bricks/Disk.clbbrick")];
        (
            outline,
            document.scene(disk).unwrap().origin().cloned().unwrap(),
        )
    };
    let (_, old_disk) = default_of(&editor, outline);

    editor.run_command(project::New).unwrap();
    editor.add_blank_graph_scene();
    let wider = DISK_BRICK.replace("default: 0.5", "default: 0.75");
    reload_entries(
        &mut editor,
        vec![brick_entry("Bricks/Disk.clbbrick", &wider)],
    );
    let here = place(&mut editor, "Bricks/Outline.clbbrick", Pos2::ZERO);
    let (outline_here, new_disk) = default_of(&editor, here);
    assert_ne!(new_disk, old_disk);
    paste(&mut editor, &text, Pos2::new(300.0, 0.0));
    let pasted = (editor.shown_graph().nodes())
        .map(|(id, _)| id)
        .find(|id| *id != here)
        .unwrap();
    let (pasted_outline, pasted_disk) = default_of(&editor, pasted);
    assert_ne!(pasted_outline, outline_here);
    assert_eq!(pasted_disk, old_disk);
    assert!(editor.document().unused().library.is_empty());
}

#[test]
fn cut_removes_the_nodes_and_a_paste_brings_them_back() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);
    editor
        .run_command(graph::Cut {
            nodes: [generator, post].into(),
        })
        .unwrap();
    assert_eq!(editor.shown_graph().nodes().count(), 0);

    paste(&mut editor, &text, Pos2::ZERO);
    assert_eq!(editor.shown_graph().nodes().count(), 2);
    assert_eq!(wires(&editor).len(), 1);
}

#[test]
fn text_that_is_not_coollab_nodes_is_refused() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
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
    connect(&mut editor, post, after, "input_image");
    let before = nodes(&editor);
    let all_before = all_nodes(&editor);

    editor
        .run_command(graph::Duplicate {
            nodes: Some([post, after].into()),
        })
        .unwrap();
    let copies: BTreeSet<NodeId> = nodes(&editor).difference(&before).copied().collect();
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
    assert_eq!(all_nodes(&editor), all_before);
}

/// Ctrl+V on the canvas pastes what the event carries.
#[test]
fn a_paste_event_pastes_on_the_canvas() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let (generator, post) = chain(&mut editor);
    let text = text_of(&mut editor, &[generator, post]);
    editor.ui().event(egui::Event::Paste(text));
    editor.settle();
    assert_eq!(editor.shown_graph().nodes().count(), 4);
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
    editor.add_blank_graph_scene();
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("red.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]))
        .save(&path)
        .unwrap();
    let scene = editor.shown_scene();
    editor
        .run_command(project::Import {
            paths: vec![path.clone()],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    let node = nodes(&editor).into_iter().next().unwrap();
    let text = text_of(&mut editor, &[node]);
    drop(picked);

    editor.run_command(project::New).unwrap();
    editor.add_blank_graph_scene();
    paste(&mut editor, &text, Pos2::ZERO);
    editor.settle();
    let pasted = nodes(&editor).into_iter().next().unwrap();
    assert_eq!(
        super::library_copies::render(&mut editor, pasted)[(2, 2)],
        image::Rgba([255, 0, 0, 255])
    );
}

/// A conversion chosen on a wire travels with it: onto the wire pasted between the UiNodes, and
/// onto the one feeding a duplicate from outside.
#[test]
fn a_wire_s_conversion_is_pasted_and_duplicated_with_it() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let number = add_intrinsic(&mut editor, scene, "value.number", Pos2::ZERO);
    let rings = place(&mut editor, "Bricks/Rings.clbbrick", Pos2::new(300.0, 0.0));
    let into_count = |node| InPin {
        node,
        input: input_id("count"),
    };
    let wire = Wire {
        from: OutPin {
            node: number,
            output: output_id(GRAPH_UI_NODE_PIN),
        },
        to: into_count(rings),
    };
    editor
        .run_command(graph::Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    let floor = Conversion {
        wire_reading: Some(WireReading::NumberToInteger(Rounding::Floor)),
        fit: Some(Fit::Clamp),
        ..Conversion::default()
    };
    editor
        .run_command(graph::SetWireConversion {
            wire: Some(wire),
            conversion: floor.clone(),
        })
        .unwrap();
    let conversion_into_a_copy = |editor: &TestEditor, before: &BTreeSet<NodeId>| {
        let copy = (wires(editor).into_iter())
            .find(|wire| !before.contains(&wire.to.node))
            .unwrap();
        editor.document().wire_conversion(copy.to).cloned()
    };

    let text = text_of(&mut editor, &[number, rings]);
    let before = nodes(&editor);
    paste(&mut editor, &text, Pos2::new(0.0, 500.0));
    assert_eq!(
        conversion_into_a_copy(&editor, &before),
        Some(floor.clone())
    );

    let before = nodes(&editor);
    editor
        .run_command(graph::Duplicate {
            nodes: Some([rings].into()),
        })
        .unwrap();
    assert_eq!(conversion_into_a_copy(&editor, &before), Some(floor));
}

/// Where a function is baked at, chosen on the wire carrying it into an ISF's image, is undone
/// and redone as a conversion is, and travels onto the wire pasted between the UiNodes.
#[test]
fn a_wire_s_resolution_is_undone_and_pasted_with_it() {
    let mut editor = TestEditor::new();
    reload_library_file_with_vertex_shader(
        &mut editor,
        "read_as_a_texture.fs",
        READ_AS_A_TEXTURE,
        READ_AS_A_TEXTURE_VERTEX,
    );
    let disk = place(&mut editor, "Bricks/Disk.clbbrick", Pos2::ZERO);
    let post = place(&mut editor, "read_as_a_texture.fs", Pos2::new(300.0, 0.0));
    let wire = Wire {
        from: OutPin {
            node: disk,
            output: output_id("main"),
        },
        to: InPin {
            node: post,
            input: input_id("input_image"),
        },
    };
    editor
        .run_command(graph::Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    let at_render_size = Conversion {
        resolution: Some(ResolutionSource::RenderSize),
        ..Conversion::default()
    };
    editor
        .run_command(graph::SetWireConversion {
            wire: Some(wire),
            conversion: at_render_size.clone(),
        })
        .unwrap();
    let chosen = |editor: &TestEditor, wire: Wire<NodeId>| {
        editor.document().wire_conversion(wire.to).cloned()
    };
    assert_eq!(chosen(&editor, wire), Some(at_render_size.clone()));
    undo(&mut editor);
    assert_eq!(chosen(&editor, wire), None);
    redo(&mut editor);
    assert_eq!(chosen(&editor, wire), Some(at_render_size.clone()));
    assert!(
        editor.take_error().is_none(),
        "it compiles, baked at the render size"
    );

    let text = text_of(&mut editor, &[disk, post]);
    let before = nodes(&editor);
    paste(&mut editor, &text, Pos2::new(0.0, 500.0));
    let copy = (wires(&editor).into_iter())
        .find(|wire| !before.contains(&wire.to.node))
        .unwrap();
    assert_eq!(chosen(&editor, copy), Some(at_render_size));
}

/// An ISF whose vertex shader ([`READ_AS_A_TEXTURE_VERTEX`]) reads its image, which no function
/// of a position can: it takes an image, which a function wired into it is baked into.
const READ_AS_A_TEXTURE: &str = r#"/*{ "INPUTS": [{ "NAME": "inputImage", "TYPE": "image" }] }*/
void main() { gl_FragColor = IMG_THIS_PIXEL(inputImage); }"#;
const READ_AS_A_TEXTURE_VERTEX: &str = r"void main() {
    isf_vertShaderInit();
    gl_Position.x += IMG_SIZE(inputImage).x * 0.0;
}";
