//! The particle scene: made from "new scene", holding the particle rules a
//! node graph may not, saved and reopened, its rules' copies updated from the
//! library.

use super::is_shown;
use crate::command::CommandCompletion;
use crate::command::commands::graph::AddNode;
use crate::command::commands::{nodes_menu, scene};
use crate::document::test_support::{SPRAY_SIZED, entry_id, rule_entry};
use crate::document::{NewScene, NodeId, SceneId, UiNodeKind};
use crate::node_graph::NodesMenuContext;
use crate::scene_library::LibraryFileChange;
use crate::test_harness::TestEditor;
use compiler::particles::Dimension;
use coollab_formats::AuthoredSceneKind;
use egui::{Key, Pos2};

const SPRAY: &str = "spray.clbparticlerule";

fn add_particle_scene(editor: &mut TestEditor) -> SceneId {
    editor
        .run_command(scene::Add {
            kind: NewScene::Particles {
                dimension: Dimension::Two,
            },
        })
        .unwrap();
    editor.shown_scene()
}

fn place_spray(editor: &mut TestEditor, scene: SceneId) -> NodeId {
    let spray = editor.node(AddNode {
        placing: entry_id(SPRAY).into(),
        scene,
        pos: Pos2::ZERO,
    });
    editor.settle();
    spray
}

fn input_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    (editor.document().node(node).unwrap().payload.scene_inputs())
        .map(|pin| pin.contract.id.to_string())
        .collect()
}

/// A particle scene holds a rule, whose pins are its inputs, and compiles
/// to show its particles; it is still one, holding its rule, once the
/// project is opened again, next to the node graph every project starts
/// with.
#[test]
fn a_particle_scene_holds_its_rule_across_a_restart() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);
    assert_eq!(input_names(&editor, spray), ["speed", "drive_velocity"]);

    let editor = editor.restart();
    let document = editor.document();
    assert_eq!(
        document.scene(particles).unwrap().authored_kind(),
        Some(AuthoredSceneKind::Particles)
    );
    assert!(matches!(
        document.node(spray).unwrap().payload.kind(),
        UiNodeKind::Rule(_)
    ));
    assert_eq!(document.authored_scene_count(), 2);
}

/// A rule's tile shows in the nodes menu of a particle scene only.
#[test]
fn the_nodes_menu_offers_rules_only_in_a_particle_scene() {
    let mut editor = TestEditor::new();
    let open = |editor: &mut TestEditor| {
        editor
            .run_command(nodes_menu::Open {
                context: NodesMenuContext::Place,
                at: None,
            })
            .unwrap();
        editor.settle();
    };
    open(&mut editor);
    assert!(is_shown(&editor, "generator.fs"));
    assert!(!is_shown(&editor, SPRAY));
    editor.ui().key_press(Key::Escape);
    editor.settle();

    add_particle_scene(&mut editor);
    open(&mut editor);
    assert!(is_shown(&editor, SPRAY));
}

/// What the menu does not offer, a command placing it is refused too.
#[test]
fn a_node_graph_refuses_a_rule() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let placed = editor.run_command(AddNode {
        placing: entry_id(SPRAY).into(),
        scene: graph,
        pos: Pos2::ZERO,
    });
    assert!(placed.is_err());
    editor.take_error();
    assert!(editor.document().nodes().next().is_none());
}

/// A rule file edited in the library is offered as an update of its copy,
/// and the UiNode placing it takes the pins of the new version once it is
/// accepted.
#[test]
fn an_edited_rule_file_updates_its_copy() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);

    let (entry, warnings) = rule_entry(SPRAY, SPRAY_SIZED);
    editor.apply_library_reload(vec![LibraryFileChange::Upsert { entry, warnings }], None);
    editor.settle();
    assert_eq!(input_names(&editor, spray), ["speed", "drive_velocity"]);

    let UiNodeKind::Rule(rule) = editor.document().node(spray).unwrap().payload.kind() else {
        panic!("a rule");
    };
    let copy = rule.entry.entry();
    let updated = editor.run_command(scene::UpdateFromOrigin { scene: copy });
    assert!(matches!(updated, Ok(CommandCompletion::Done(_))));
    editor.settle();
    assert_eq!(
        input_names(&editor, spray),
        ["speed", "size", "drive_velocity", "drive_radius"]
    );
}
