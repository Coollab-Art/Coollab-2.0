//! A project's particle rule reflected off the UI thread: an edit of its file leaves it pending,
//! its UiNodes keeping the pins of its last reflection, until a task lands its new one; a particle
//! scene compiles only once its rules are reflected; a rule failing in its scene's dimension says
//! why on its UiNode at once.

use super::particles::{SPRAY, add_particle_scene, input_names, place_spray};
use crate::command::commands::graph::AddNode;
use crate::command::commands::scene;
use crate::document::test_support::{SPRAY_SIZED, entry_id, rule_entry};
use crate::document::{NodeId, RuleReflection, UiNodeKind};
use crate::errors::StatusKey;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use coollab_scenes::LibraryFileChange;
use egui::Pos2;
use utils::ErrorKind;

/// The library file `name` edited to hold the rule `text`, as its watcher hands it on: the
/// project's copies current with it take it at once (hot reload).
pub(super) fn reload_rule_file(editor: &mut TestEditor, name: &str, text: &str) {
    let (entry, warnings) = rule_entry(name, text);
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
}

/// The reflection of the rule the Rule UiNode `node` places.
pub(super) fn reflection_of(editor: &TestEditor, node: NodeId) -> &RuleReflection {
    let UiNodeKind::Rule(call) = editor.document().node(node).unwrap().payload.kind() else {
        panic!("a Rule UiNode");
    };
    &editor.document().entries().rules[&call.entry].reflection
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
    editor.settle();
    let status = (editor.errors.status(&StatusKey::Interface(lifted)))
        .expect("the rule does not compile in 2D");
    assert_eq!(status.nodes(), [lifted]);
    assert_eq!(editor.take_error().unwrap().kind(), ErrorKind::User);
    assert_eq!(editor.compiles_ended(), compiles);
}
