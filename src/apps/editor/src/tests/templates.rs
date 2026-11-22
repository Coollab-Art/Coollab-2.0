//! Graph scenes made from a template: the Inputs and Outputs playing their
//! archetype's parts, which stay for the scene's whole life - no delete, cut
//! or conversion takes them away, and a copy of one plays no part.

use super::place;
use crate::command::commands::graph::{Connect, ConvertToLocalValue, Cut, Delete, Duplicate};
use crate::command::commands::scene::{self, AddedScene};
use crate::command::CommandCompletion;
use crate::document::{NodeId, SceneId};
use crate::test_harness::TestEditor;
use coollab_formats::{GRAPH_UI_NODE_PIN, GraphTemplate};
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use slots::{Archetype, ArchetypePart};
use std::collections::BTreeSet;
use strum::IntoEnumIterator;

fn add_scene(editor: &mut TestEditor, template: GraphTemplate) -> SceneId {
    let answer = editor.run_command_json(scene::Add {
        scene: AddedScene::Graph { template },
    });
    serde_json::from_value(answer["scene"].clone()).unwrap()
}

/// The UiNodes of `scene` playing a part, by the part they play.
fn locked(editor: &TestEditor, scene: SceneId) -> Vec<(NodeId, ArchetypePart)> {
    (editor.document().scene_graph(scene).unwrap().nodes())
        .filter_map(|(id, node)| Some((id, node.payload.kind().archetype_part()?)))
        .collect()
}

fn part_of(editor: &TestEditor, scene: SceneId, part: ArchetypePart) -> NodeId {
    (locked(editor, scene).into_iter())
        .find(|(_, played)| *played == part)
        .map(|(node, _)| node)
        .unwrap()
}

/// A new project starts with an image generator, its Output locked.
#[test]
fn a_new_project_starts_with_an_image_generator() {
    let editor = TestEditor::new_as_shipped();
    let scene = editor.shown_scene();
    assert_eq!(
        locked(&editor, scene).into_iter().map(|(_, part)| part).collect::<Vec<_>>(),
        [ArchetypePart::GeneratorOutput]
    );
}

/// Each template makes a scene of its archetype, its parts played by the
/// UiNodes it holds.
#[test]
fn a_scene_added_from_a_template_has_its_archetype() {
    let mut editor = TestEditor::new();
    for template in GraphTemplate::iter() {
        let scene = add_scene(&mut editor, template);
        editor.settle();
        let interface = editor.document().interface(scene).unwrap();
        let archetype = interface.signature().archetype();
        let expected = match template {
            GraphTemplate::ImageGenerator => Archetype::Generator,
            GraphTemplate::ImageModifier => Archetype::Modifier,
            GraphTemplate::ImageTransition => Archetype::Transition,
            GraphTemplate::ImageBlend => Archetype::Blend,
        };
        assert_eq!(archetype, Some(expected), "{}", template.label());
    }
}

/// Deleting or cutting a chain through a locked UiNode removes only the
/// others, and bridges nothing over the one that stays.
#[test]
fn delete_and_cut_leave_a_locked_node_and_bridge_nothing_over_it() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor, GraphTemplate::ImageModifier);
    let input = part_of(&editor, scene, ArchetypePart::ModifierInput);
    let output = part_of(&editor, scene, ArchetypePart::ModifierOutput);
    let post = place(&mut editor, "post.fs", Pos2::ZERO);
    let wires = [
        Wire {
            from: OutPin {
                node: input,
                output: crate::document::output_id(GRAPH_UI_NODE_PIN),
            },
            to: InPin {
                node: post,
                input: crate::document::input_id("input_image"),
            },
        },
        Wire {
            from: OutPin {
                node: post,
                output: crate::document::output_id("image"),
            },
            to: InPin {
                node: output,
                input: crate::document::input_id(GRAPH_UI_NODE_PIN),
            },
        },
    ];
    for wire in wires {
        editor
            .run_command(Connect {
                from: wire.from,
                to: wire.to,
                quick_fix: None,
            })
            .unwrap();
    }

    // The whole chain, with the bridge the canvas works out over `input`.
    let bridge = Wire {
        from: wires[1].from,
        to: wires[0].to,
    };
    editor
        .run_command(Delete {
            nodes: vec![input, post],
            wires: Vec::new(),
            bridges: vec![bridge],
        })
        .unwrap();
    let graph = editor.document().scene_graph(scene).unwrap();
    assert!(graph.contains(input) && !graph.contains(post));
    assert!(graph.wires().is_empty());

    let cut = editor.run_command(Cut {
        nodes: BTreeSet::from([input, output]),
    });
    assert!(matches!(cut, Ok(CommandCompletion::Unavailable { .. })));
    assert_eq!(locked(&editor, scene).len(), 2);
}

/// A pasted or duplicated copy of a locked UiNode plays no part: the scene
/// keeps one of each.
#[test]
fn a_copy_of_a_locked_node_plays_no_part() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor, GraphTemplate::ImageModifier);
    let input = part_of(&editor, scene, ArchetypePart::ModifierInput);
    editor.paste_copy_of(BTreeSet::from([input]), Pos2::new(0.0, 500.0));
    editor
        .run_command(Duplicate {
            nodes: Some(BTreeSet::from([input])),
        })
        .unwrap();
    assert_eq!(locked(&editor, scene).len(), 2);
    assert_eq!(
        editor.document().scene_graph(scene).unwrap().nodes().count(),
        4
    );
}

/// A locked Input plays the scene's part: it never becomes a Value.
#[test]
fn converting_a_locked_input_is_unavailable() {
    let mut editor = TestEditor::new();
    let scene = add_scene(&mut editor, GraphTemplate::ImageTransition);
    let progress = part_of(&editor, scene, ArchetypePart::TransitionProgress);
    let converted = editor.run_command(ConvertToLocalValue {
        node: Some(progress),
    });
    assert!(matches!(
        converted,
        Ok(CommandCompletion::Unavailable { .. })
    ));
    assert_eq!(locked(&editor, scene).len(), 4);
}
