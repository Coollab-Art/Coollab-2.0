//! A project's particle rule reflected off the UI thread: an edit of its file leaves it pending,
//! its UiNodes keeping the pins of its last reflection, until a task lands its new one; a particle
//! scene compiles only once its rules are reflected; a rule failing in its scene's dimension says
//! why on its UiNode at once.

use super::particles::{SPRAY, add_particle_scene, input_names, place_spray};
use super::reload_rule_file;
use crate::command::commands::graph::AddNode;
use crate::command::commands::{Placing, SceneToRun, scene};
use crate::document::test_support::{SPRAY_POSITIONED, SPRAY_SIZED, entry_id};
use crate::document::{NodeId, StoredKind};
use crate::errors::StatusKey;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use coollab_formats::RuleReflection;
use egui::Pos2;
use utils::ErrorKind;

/// The reflection of the rule the Rule UiNode `node` places.
pub(super) fn reflection_of(editor: &TestEditor, node: NodeId) -> &RuleReflection {
    let StoredKind::Rule(call) = editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .kind()
        .to_stored()
    else {
        panic!("a Rule UiNode");
    };
    let derived = &editor.document().entries().rules[&call.entry];
    &derived.rule.as_ref().unwrap().reflection
}

/// The edit returns with the rule pending; the reflection lands once a task ran it.
#[test]
fn an_edited_rule_file_is_reflected_on_a_task_not_in_the_edit() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);
    assert!(!reflection_of(&editor, spray).is_pending());

    reload_rule_file(&mut editor, SPRAY, SPRAY_SIZED);
    assert!(reflection_of(&editor, spray).is_pending());

    editor.settle();
    assert!(!reflection_of(&editor, spray).is_pending());
    assert_eq!(
        input_names(&editor, spray),
        ["speed", "size", "drive_velocity", "drive_size"]
    );
}

/// No flicker while a file is edited: a rule reflected again keeps its last pins meanwhile.
#[test]
fn a_ui_node_keeps_its_pins_while_its_rule_is_pending_again() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);

    reload_rule_file(&mut editor, SPRAY, SPRAY_SIZED);
    assert!(reflection_of(&editor, spray).is_pending());
    assert_eq!(input_names(&editor, spray), ["speed", "drive_velocity"]);
}

/// A compile against a rule's last reflection would be stale on arrival: the particle scene's
/// compile waits for the reflection to land.
#[test]
fn a_particle_scenes_compile_starts_only_once_its_rules_are_reflected() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);
    let compiled = editor.last_compiled_scene_key();

    reload_rule_file(&mut editor, SPRAY, SPRAY_SIZED);
    // Its first frame starts the reflection; the reflection's result lands on a later one.
    editor.step();
    assert!(reflection_of(&editor, spray).is_pending());
    assert_eq!(editor.last_compiled_scene_key(), compiled);

    editor.settle();
    assert!(!reflection_of(&editor, spray).is_pending());
    assert_ne!(editor.last_compiled_scene_key(), compiled);
    assert_eq!(
        editor.last_compiled_scene_key(),
        editor.document().compiled_scene_key(particles).ok()
    );
}

/// A rule setting where its particles start in 3D only: its `z` is no component of a 2D vector.
const LIFTED: &str = r#"
```json5
{
    inputs: [{id: "height", type: "Number", default: 0.5}],
    outputs: [{role: "init", type: {parameters: [{role: "element_id"}], returns: {role: "position"}}}],
}
```

```wgsl
fn init(element_id: u32) -> Vector { var at = Vector(); at.z = height(); return at; }
```
"#;

/// Placed in a 2D particle scene the preview does not show, a rule compiling in 3D only says why
/// on its UiNode once reflected, as a status on it, with no compile to report it.
#[test]
fn a_rule_failing_in_2d_says_why_on_its_ui_node_without_a_compile() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    editor.run_command(scene::Show { scene: graph }).unwrap();
    reload_rule_file(&mut editor, "lifted.clbbrick", LIFTED);
    editor.settle();
    let compiles = editor.compiles_ended();

    let lifted = editor.node(AddNode {
        placing: entry_id("lifted.clbbrick").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    // Read in the background, the scene placing it not shown: `settle` does not wait for it.
    editor.step_until("the rule does not compile in 2D", |editor| {
        editor
            .errors
            .status(&StatusKey::Interface(lifted))
            .is_some()
    });
    let status = (editor.errors.status(&StatusKey::Interface(lifted)))
        .expect("the rule does not compile in 2D");
    assert_eq!(status.nodes(), [lifted]);
    assert_eq!(editor.take_error().unwrap().kind(), ErrorKind::User);
    assert_eq!(editor.compiles_ended(), compiles);
}

/// A rule edited again while pending is never read half-new - its new declaration beside its last
/// reflection, which disagree on what it writes: the particle scene placing it, and the graph
/// placing that scene, are pending until it lands, then take it whole, with no error.
#[test]
fn a_rule_edited_while_pending_is_never_read_half_new() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);
    editor.run_command(scene::Show { scene: graph }).unwrap();
    editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(particles)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();

    reload_rule_file(&mut editor, SPRAY, SPRAY_SIZED);
    editor.step();
    reload_rule_file(&mut editor, SPRAY, SPRAY_POSITIONED);
    assert!(reflection_of(&editor, spray).is_pending());
    for scene in [particles, graph] {
        let derived = editor.document().compilable_scenes().get(scene).unwrap();
        assert!(derived.interface().is_pending());
    }
    editor.step();

    editor.settle();
    assert!(!reflection_of(&editor, spray).is_pending());
    for scene in [particles, graph] {
        let derived = editor.document().compilable_scenes().get(scene).unwrap();
        assert!(derived.interface().ready().is_some());
    }
    assert!(editor.take_error().is_none());
}
