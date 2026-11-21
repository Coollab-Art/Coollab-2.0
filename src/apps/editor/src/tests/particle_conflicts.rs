//! A particle scene's conflicts resolved as the most recent change wins -
//! placing a rule, turning a toggle on, enabling a rule or the population, a
//! rule file changing - in the change's undo entry, with a notice; its
//! toggles and `enabled` recompiling it, and its hints.

use crate::command::commands::graph::{AddNode, SetEnabled, SetPinValue};
use crate::command::commands::{history, nodes_menu, scene};
use crate::document::test_support::{SPRAY_POSITIONED, entry_id, rule_entry};
use crate::document::{AuthoredSceneSpec, NodeId, SceneId, UiNodeKind, input_id};
use crate::errors::StatusKey;
use crate::node_graph::NodesMenuContext;
use crate::scene_library::LibraryFileChange;
use crate::test_harness::TestEditor;
use compiler::particles::Dimension;
use coollab_formats::ui_graph::ParticleHint;
use egui::Pos2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use slots::prelude::{BoolValue, NumberValue, Value};

/// A particle scene shown, its hints expected whenever they come.
fn add_particle_scene(editor: &mut TestEditor) -> SceneId {
    editor.expect_errors_carrying::<ParticleHint>();
    editor
        .run_command(scene::Add {
            spec: AuthoredSceneSpec::Particles {
                dimension: Dimension::Two,
            },
        })
        .unwrap();
    editor.shown_scene()
}

fn place(editor: &mut TestEditor, scene: SceneId, file: &str) -> NodeId {
    let node = editor.node(AddNode {
        placing: entry_id(file).into(),
        scene,
        pos: Pos2::ZERO,
    });
    editor.settle();
    node
}

fn place_population(editor: &mut TestEditor, scene: SceneId) -> NodeId {
    let node = editor.node(AddNode {
        placing: crate::command::commands::Placing::OwnUiNode("particles.from_table".to_owned()),
        scene,
        pos: Pos2::ZERO,
    });
    editor.settle();
    node
}

/// Whether `node`'s `drive_position` toggle is set off.
fn drives_position(editor: &TestEditor, node: NodeId) -> bool {
    let set = (editor.document().node(node).unwrap().payload)
        .pin_value(input_id("drive_position"))
        .cloned();
    set != Some(Value::Bool(BoolValue(false)))
}

fn enabled(editor: &TestEditor, node: NodeId) -> bool {
    editor.document().node(node).unwrap().payload.enabled()
}

/// What the compile errors and hints said, drained: these tests are about
/// what is turned off, not what an unfinished system misses.
fn drain_errors(editor: &mut TestEditor) {
    while editor.take_error().is_some() {}
}

fn last_notice(editor: &TestEditor) -> String {
    editor
        .notices()
        .last()
        .map(|notice| notice.to_string())
        .unwrap_or_default()
}

/// Placing an Init rule setting where newborns start, after two spawners
/// each setting where theirs do, turns both spawners' toggle off, in the
/// placing's undo entry, with a notice naming them; one undo brings both
/// back with the rule gone, and the notice is not shown again.
#[test]
fn placing_an_init_rule_turns_the_spawners_toggles_off_in_its_undo_entry() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let first = place(&mut editor, particles, "click.clbparticlerule");
    let second = place(&mut editor, particles, "click.clbparticlerule");
    assert!(editor.notices().is_empty());

    let sphere = place(&mut editor, particles, "sphere.clbparticlerule");
    assert!(!drives_position(&editor, first));
    assert!(!drives_position(&editor, second));
    assert!(drives_position(&editor, sphere));
    let notice = last_notice(&editor);
    let label = |node: NodeId| {
        (editor
            .document()
            .node(node)
            .unwrap()
            .payload
            .instance_label())
        .to_owned()
    };
    assert!(notice.contains(&label(first)) && notice.contains(&label(second)));

    let notices = editor.notices().len();
    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert!(editor.document().node(sphere).is_none());
    assert!(drives_position(&editor, first) && drives_position(&editor, second));
    editor.run_command(history::Redo).unwrap();
    editor.settle();
    assert!(!drives_position(&editor, first) && !drives_position(&editor, second));
    assert_eq!(editor.notices().len(), notices);
    drain_errors(&mut editor);
}

/// A toggle turned back on is the most recent change: it wins over the
/// rule that won before.
#[test]
fn a_toggle_turned_on_turns_the_others_off() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let click = place(&mut editor, particles, "click.clbparticlerule");
    let sphere = place(&mut editor, particles, "sphere.clbparticlerule");
    assert!(!drives_position(&editor, click));

    editor
        .run_command(SetPinValue {
            node: click,
            pin: "drive_position".to_owned(),
            value: Some(Value::Bool(BoolValue(true))),
        })
        .unwrap();
    editor.settle();
    assert!(drives_position(&editor, click));
    assert!(!drives_position(&editor, sphere));
    drain_errors(&mut editor);
}

/// The population is exclusive with spawners: placing one disables the
/// population, kept with its wiring; enabling the population back disables
/// the spawner.
#[test]
fn a_population_and_a_spawner_resolve_on_enabled() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let population = place_population(&mut editor, particles);
    let click = place(&mut editor, particles, "click.clbparticlerule");
    assert!(!enabled(&editor, population));
    assert!(enabled(&editor, click));

    editor
        .run_command(SetEnabled {
            node: population,
            enabled: true,
        })
        .unwrap();
    editor.settle();
    assert!(enabled(&editor, population));
    assert!(!enabled(&editor, click));
    assert!(!last_notice(&editor).is_empty());
    drain_errors(&mut editor);
}

/// A rule file changed on disk is the most recent change: once its copy
/// follows it, what conflicts with its UiNodes is turned off, off the undo
/// history, and the user told.
#[test]
fn a_rule_file_update_introducing_a_conflict_resolves_it() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbparticlerule");
    let sphere = place(&mut editor, particles, "sphere.clbparticlerule");
    let UiNodeKind::Rule(rule) = editor.document().node(spray).unwrap().payload.kind() else {
        panic!("a rule");
    };
    let copy = rule.entry.entry();
    editor
        .run_command(scene::SetFollowsOrigin {
            scene: copy,
            follows: true,
        })
        .unwrap();
    let changes_before = editor.document().own_change_count();
    let notices = editor.notices().len();

    let (entry, warnings) = rule_entry("spray.clbparticlerule", SPRAY_POSITIONED);
    editor.apply_library_reload(vec![LibraryFileChange::Upsert { entry, warnings }], None);
    editor.settle();
    assert!(drives_position(&editor, spray));
    assert!(!drives_position(&editor, sphere));
    assert_eq!(editor.notices().len(), notices + 1);
    // Changes of this session the project saves: it is modified.
    assert!(editor.document().own_change_count() > changes_before);
    drain_errors(&mut editor);
}

/// A rule's `drive_<role>` toggle and its being enabled are compiled into
/// its scene: changing one recompiles, a plain value does not.
#[test]
fn a_toggle_recompiles_and_a_value_does_not() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbparticlerule");
    let key = |editor: &TestEditor| editor.document().compiled_scene_key(particles).unwrap();
    let before = key(&editor);

    editor
        .run_command(SetPinValue {
            node: spray,
            pin: "speed".to_owned(),
            value: Some(Value::Number(NumberValue(3.0))),
        })
        .unwrap();
    assert_eq!(key(&editor), before);

    editor
        .run_command(SetPinValue {
            node: spray,
            pin: "drive_velocity".to_owned(),
            value: Some(Value::Bool(BoolValue(false))),
        })
        .unwrap();
    let toggled = key(&editor);
    assert_ne!(toggled, before);

    editor
        .run_command(SetEnabled {
            node: spray,
            enabled: false,
        })
        .unwrap();
    assert_ne!(key(&editor), toggled);
    drain_errors(&mut editor);
}

/// What placing a rule would turn off is worked out without placing it:
/// what the nodes menu tells on hover.
#[test]
fn placing_a_rule_says_what_it_would_turn_off() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let click = place(&mut editor, particles, "click.clbparticlerule");
    let sphere = (editor.scene_library())
        .find(&entry_id("sphere.clbparticlerule"))
        .and_then(|entry| entry.rule().cloned())
        .unwrap();
    let turns_off = editor
        .document()
        .placing_rule_turns_off(particles, &sphere)
        .unwrap();
    assert_eq!(turns_off.len(), 1);
    assert!(drives_position(&editor, click), "nothing turned off yet");
    let kill = (editor.scene_library())
        .find(&entry_id("kill_old.clbparticlerule"))
        .and_then(|entry| entry.rule().cloned())
        .unwrap();
    assert_eq!(
        (editor.document().placing_rule_turns_off(particles, &kill)).unwrap(),
        Vec::<String>::new()
    );
}

/// Hovering a rule in the nodes menu shows its doc, and what placing it
/// would turn off.
#[test]
fn hovering_a_rule_in_the_nodes_menu_shows_its_doc_and_what_it_turns_off() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_population(&mut editor, particles);
    editor
        .run_command(nodes_menu::Open {
            context: NodesMenuContext::Place,
            at: None,
        })
        .unwrap();
    editor.settle();
    // A tooltip shows at once, the pointer moving or not.
    (editor.ui().ctx).all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    // In the first row, in view.
    editor.ui().get_by_label("click.clbparticlerule").hover();
    editor.settle();
    assert!(editor.ui().query_by_label_contains("clicks").is_some());
    assert!(editor.ui().query_by_label_contains("turns off").is_some());
    drain_errors(&mut editor);
}

fn disabled_spin_buttons(editor: &TestEditor) -> usize {
    (editor.ui().query_all_by_role(Role::SpinButton))
        .filter(|button| button.accesskit_node().is_disabled())
        .count()
}

/// An input reaching only what a toggle drives is greyed out in the
/// Inspector while that toggle is off.
#[test]
fn an_input_is_greyed_while_what_it_reaches_is_not_driven() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let sized = place(&mut editor, particles, "sized.clbparticlerule");
    assert_eq!(disabled_spin_buttons(&editor), 0);

    editor
        .run_command(SetPinValue {
            node: sized,
            pin: "drive_radius".to_owned(),
            value: Some(Value::Bool(BoolValue(false))),
        })
        .unwrap();
    editor.settle();
    assert_eq!(disabled_spin_buttons(&editor), 1, "the size, not the speed");
}

fn hints(editor: &TestEditor) -> Vec<ParticleHint> {
    (editor.errors.statuses())
        .filter_map(|(key, _)| match key {
            StatusKey::ParticleHint(hint) => Some(*hint),
            _ => None,
        })
        .collect()
}

/// A pool whose spawner sets no position and which nothing kills gets both
/// hints; an Init rule setting where newborns start and a kill rule clear
/// them.
#[test]
fn the_hints_appear_and_clear() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place(&mut editor, particles, "spray.clbparticlerule");
    assert_eq!(
        hints(&editor),
        [
            ParticleHint::NothingInitializesPosition,
            ParticleHint::ParticlesNeverDie
        ]
    );

    place(&mut editor, particles, "sphere.clbparticlerule");
    assert_eq!(hints(&editor), [ParticleHint::ParticlesNeverDie]);
    place(&mut editor, particles, "kill_old.clbparticlerule");
    assert_eq!(hints(&editor), []);
    drain_errors(&mut editor);
}
