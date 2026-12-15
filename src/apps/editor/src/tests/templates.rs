//! Graph scenes made from a template: the Inputs and Outputs playing their
//! archetype's parts, which stay for the scene's whole life - no delete, cut
//! or conversion takes them away, and a copy of one plays no part.

use super::{on_screen, place};
use crate::command::CommandCompletion;
use crate::command::commands::canvas::Select;
use crate::command::commands::graph::{
    AddNode, Connect, ConvertToLocalValue, Cut, Delete, Duplicate,
};
use crate::command::commands::scene::{self, NewScene};
use crate::command::commands::{Placing, SceneToRun};
use crate::document::output_ui_node_pin;
use crate::document::test_support::input_ui_node_pin;
use crate::document::{AuthoredId, SceneId, UiNodeKind, input_id, output_id};
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use coollab_formats::{DEFAULT_FUNCTION_INPUT, GraphTemplate};
use egui::{Key, Pos2, vec2};
use egui_noodle::{InPin, OutPin, Wire};
use slots::ArchetypePart;
use std::collections::{BTreeMap, BTreeSet};

fn add_scene(editor: &mut TestEditor, template: GraphTemplate) -> SceneId {
    let answer = editor.run_command_json(scene::Add {
        scene: NewScene::Graph { template },
    });
    serde_json::from_value(answer["scene"].clone()).unwrap()
}

/// The UiNodes of `scene` playing a part, with the part each plays.
fn played_parts(editor: &TestEditor, scene: SceneId) -> Vec<(AuthoredId, ArchetypePart)> {
    (editor.document().scene_graph(scene).unwrap().nodes())
        .filter_map(|(id, node)| Some((id, node.payload.kind().archetype_part()?)))
        .collect()
}

fn playing(editor: &TestEditor, scene: SceneId, part: ArchetypePart) -> AuthoredId {
    (played_parts(editor, scene).into_iter())
        .find(|(_, played)| *played == part)
        .map(|(node, _)| node)
        .unwrap()
}

/// A new project starts with an image generator, its Output playing its
/// part.
#[test]
fn a_new_project_starts_with_an_image_generator() {
    let editor = TestEditor::new();
    let scene = editor.shown_scene();
    let parts: Vec<ArchetypePart> = (played_parts(&editor, scene).into_iter())
        .map(|(_, part)| part)
        .collect();
    assert_eq!(parts, [ArchetypePart::GeneratorOutput]);
}

/// A scene added from a template is of its archetype, its parts played by
/// the UiNodes the command added (each template's are unit-tested).
#[test]
fn a_scene_added_from_a_template_has_its_archetype() {
    let mut editor = TestEditor::new();
    let template = GraphTemplate::ImageTransition;
    let scene = add_scene(&mut editor, template);
    editor.settle();
    let interface = editor.document().interface(scene).unwrap();
    assert_eq!(interface.archetype(), Some(template.archetype()));
}

/// Deleting a modifier's Input with the UiNode it feeds removes only that
/// UiNode, and reconnects the Input to the Output over it; a cut of only the
/// UiNodes playing parts is unavailable.
#[test]
fn delete_and_cut_leave_the_nodes_playing_parts() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor, GraphTemplate::ImageModifier);
    let input = playing(&editor, scene, ArchetypePart::ModifierInput);
    let output = playing(&editor, scene, ArchetypePart::ModifierOutput);
    let post = place(&mut editor, "post.fs", Pos2::ZERO);
    let into_post = InPin {
        node: post,
        input: input_id("input_image"),
    };
    let into_output = output_ui_node_pin(output);
    let out_of_input = input_ui_node_pin(input);
    let out_of_post = OutPin {
        node: post,
        output: output_id("image"),
    };
    for (from, to) in [(out_of_input, into_post), (out_of_post, into_output)] {
        editor
            .run_command(Connect {
                from,
                to,
                quick_fix: None,
            })
            .unwrap();
    }

    editor
        .run_command(Select {
            nodes: BTreeSet::from([input, post]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    let below_the_nodes = editor.node_graph().canvas.view.center + vec2(0.0, 250.0);
    editor.ui().event(egui::Event::PointerMoved(on_screen(
        &editor,
        below_the_nodes,
    )));
    editor.step();
    editor.ui().key_press(Key::Delete);
    editor.settle();
    let graph = editor.document().scene_graph(scene).unwrap();
    assert!(graph.contains(input) && !graph.contains(post));
    let reconnection = Wire {
        from: out_of_input,
        to: into_output,
    };
    assert_eq!(graph.wires(), [reconnection]);

    // A client's delete naming it is refused: its reconnections would be wrong.
    let delete = editor.try_run_command(Delete {
        nodes: vec![input],
        wires: Vec::new(),
        reconnections: Vec::new(),
    });
    assert!(matches!(delete, Ok(CommandCompletion::Unavailable { .. })));
    let cut = editor.try_run_command(Cut {
        nodes: BTreeSet::from([input, output]),
    });
    assert!(matches!(cut, Ok(CommandCompletion::Unavailable { .. })));
    assert_eq!(played_parts(&editor, scene).len(), 2);
}

/// A pasted or duplicated copy of a UiNode playing a part plays none: the
/// scene keeps one UiNode per part.
#[test]
fn a_copy_of_a_node_playing_a_part_plays_none() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor, GraphTemplate::ImageModifier);
    let input = playing(&editor, scene, ArchetypePart::ModifierInput);
    editor.paste_copy_of(BTreeSet::from([input]), Pos2::new(0.0, 500.0));
    editor
        .run_command(Duplicate {
            nodes: Some(BTreeSet::from([input])),
        })
        .unwrap();
    assert_eq!(played_parts(&editor, scene).len(), 2);
    // Not the image each Input owns, what it shows on its own.
    let node_count = (editor.document().scene_graph(scene).unwrap().nodes())
        .filter(|(_, node)| node.payload.owner().is_none())
        .count();
    assert_eq!(node_count, 4);
}

/// An Input playing a part never becomes a Value.
#[test]
fn converting_an_input_playing_a_part_is_unavailable() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor, GraphTemplate::ImageTransition);
    let progress = playing(&editor, scene, ArchetypePart::TransitionProgress);
    let converted = editor.try_run_command(ConvertToLocalValue {
        node: Some(progress),
    });
    assert!(matches!(
        converted,
        Ok(CommandCompletion::Unavailable { .. })
    ));
    assert_eq!(played_parts(&editor, scene).len(), 4);
}

/// The scene each input of `owner` places while nothing is wired into it, by input: the UiNodes it
/// owns.
fn owned_scenes(editor: &TestEditor, owner: AuthoredId) -> BTreeMap<String, SceneId> {
    let graph = editor.document().graph_of(owner).unwrap();
    (graph.nodes())
        .filter_map(|(_, node)| {
            let (owned_by, input) = node.payload.owner()?.fed()?;
            let UiNodeKind::Scene(placed) = node.payload.kind() else {
                return None;
            };
            (owned_by == owner).then(|| (input.to_string(), placed.scene))
        })
        .collect()
}

/// A Transition scene's From and To place a Checkerboard and a Radial Gradient while nothing is
/// wired into them, as a Brick transition's do: the project holds their copies, each Input shown
/// on its own reads its own, and the scene placed unwired places them.
#[test]
fn a_transition_scene_s_images_default_to_a_checkerboard_and_a_radial_gradient() {
    let mut editor = TestEditor::new();
    let parent = editor.shown_scene();
    let scene = add_scene(&mut editor, GraphTemplate::ImageTransition);
    editor.settle();
    let copies = &editor
        .document()
        .dependencies(scene)
        .unwrap()
        .owned_entry_copies;
    let checkerboard = copies[&"coollab::Checkerboard".parse().unwrap()];
    let radial_gradient = copies[&"coollab::Radial Gradient".parse().unwrap()];

    for (part, copy) in [
        (ArchetypePart::TransitionFrom, checkerboard),
        (ArchetypePart::TransitionTo, radial_gradient),
    ] {
        let input = playing(&editor, scene, part);
        let default = BTreeMap::from([(DEFAULT_FUNCTION_INPUT.to_owned(), copy)]);
        assert_eq!(owned_scenes(&editor, input), default, "{part:?}");
    }

    editor.run_command(scene::Show { scene: parent }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(scene)),
        place_at: PlaceAt::Free {
            scene: parent,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let from_and_to = BTreeMap::from([
        ("from".to_owned(), checkerboard),
        ("to".to_owned(), radial_gradient),
    ]);
    assert_eq!(owned_scenes(&editor, placed), from_and_to);
}
