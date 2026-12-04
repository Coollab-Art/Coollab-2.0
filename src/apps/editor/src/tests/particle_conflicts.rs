//! A particle scene's conflicts resolved as the most recent change wins -
//! placing a rule however it is placed, turning a toggle on, enabling a rule
//! or the population, a rule file changing - in the change's undo entry,
//! with a notice, and a filter a rule become a spawner holds removed; the
//! columns of its population's Table its rules override, said; its toggles
//! and `enabled` recompiling it, what keeps its particles and what seeds
//! them again, and its hints.

use super::{forget_library_files, open_nodes_menu};
use crate::command::commands::graph::{
    AddNode, Connect, Delete, MoveNodes, Paste, SetEnabled, SetFilter, SetLabel, SetPinValue,
};
use crate::command::commands::scene::NewScene;
use crate::command::commands::{Placing, SceneToRun};
use crate::command::commands::{canvas, history, project, scene, table};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::test_support::{
    CLICK, SPHERE_FARTHER, SPRAY, SPRAY_POSITIONED, entry_id, rule_entry,
};
use crate::document::{NodeId, SceneId, UiNodeKind, input_id, output_id};
use crate::errors::StatusKey;
use crate::placeable::DanglingWire;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use crate::type_look::Family;
use compiler::particles::Dimension;
use coollab_formats::ui_graph::ParticleHint;
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene};
use coollab_scenes::LibraryFileChange;
use egui::Pos2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_noodle::{InPin, NodeMove, OutPin};
use slots::prelude::{BoolValue, NumberValue, Value};
use slots::{ElementRole, SlotId, ValueType};
use std::collections::BTreeSet;

/// A particle scene shown, its hints expected whenever they come.
fn add_particle_scene(editor: &mut TestEditor) -> SceneId {
    editor.expect_errors_carrying::<ParticleHint>();
    editor
        .run_command(scene::Add {
            scene: NewScene::Particles {
                dimension: Dimension::Two,
            },
        })
        .unwrap();
    editor.shown_scene()
}

fn place(editor: &mut TestEditor, scene: SceneId, file: &str) -> NodeId {
    let node = editor.node(AddNode {
        placing: entry_id(file).into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    node
}

fn place_population(editor: &mut TestEditor, scene: SceneId) -> NodeId {
    let node = editor.node(AddNode {
        placing: Placing::Intrinsic("particles.from_table".to_owned()),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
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
    let first = place(&mut editor, particles, "click.clbbrick");
    let second = place(&mut editor, particles, "click.clbbrick");
    assert!(editor.notices().is_empty());

    let sphere = place(&mut editor, particles, "sphere.clbbrick");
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

/// An Init rule filtered to one spawner's particles joins only its births:
/// the other spawner's toggle then turns back on with no conflict, and the
/// filter is undone like any edit.
#[test]
fn an_init_rule_filtered_to_one_spawner_conflicts_with_it_alone() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let first = place(&mut editor, particles, "click.clbbrick");
    let second = place(&mut editor, particles, "click.clbbrick");
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    assert!(!drives_position(&editor, first) && !drives_position(&editor, second));

    editor
        .run_command(SetFilter {
            node: sphere,
            sources: vec![first],
            condition: Some("age < 1.0".to_owned()),
        })
        .unwrap();
    editor.settle();
    let notices = editor.notices().len();
    editor
        .run_command(SetPinValue {
            node: second,
            pin: SlotId::new("drive_position").unwrap(),
            value: Some(Value::Bool(BoolValue(true))),
        })
        .unwrap();
    editor.settle();
    assert!(drives_position(&editor, second) && drives_position(&editor, sphere));
    assert!(!drives_position(&editor, first));
    assert_eq!(editor.notices().len(), notices, "nothing was turned off");

    let filter = |editor: &TestEditor| {
        editor
            .document()
            .node(sphere)
            .unwrap()
            .payload
            .filter()
            .clone()
    };
    assert_eq!(filter(&editor).condition.as_deref(), Some("age < 1.0"));
    editor.run_command(history::Undo).unwrap();
    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert!(filter(&editor).lets_every_particle_pass());
    drain_errors(&mut editor);
}

/// A filter names only sources of its scene: deleting one drops it from
/// every filter, in the deletion's undo entry, and a copy pasted into
/// another scene drops those that are not there - each would pass no
/// particle while the Inspector, listing the scene's sources, showed it
/// passing every one.
#[test]
fn a_filter_names_only_sources_of_its_scene() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let first = place(&mut editor, particles, "click.clbbrick");
    let second = place(&mut editor, particles, "click.clbbrick");
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    editor
        .run_command(SetFilter {
            node: sphere,
            sources: vec![first, second],
            condition: None,
        })
        .unwrap();
    editor.settle();
    let sources = |editor: &TestEditor, node: NodeId| {
        (editor
            .document()
            .node(node)
            .unwrap()
            .payload
            .filter()
            .sources)
            .clone()
    };
    let copied = editor.portable_text(BTreeSet::from([sphere]));

    editor
        .run_command(Delete {
            nodes: vec![first],
            wires: Vec::new(),
            bridges: Vec::new(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(sources(&editor, sphere), [second]);
    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert_eq!(sources(&editor, sphere), [first, second]);

    let pasted_into = |editor: &mut TestEditor, scene: SceneId| {
        let before: BTreeSet<NodeId> = editor.document().nodes().map(|(id, _)| id).collect();
        editor
            .run_command(Paste {
                scene,
                at: Pos2::ZERO,
                text: copied.clone(),
            })
            .unwrap();
        editor.settle();
        let pasted = (editor.document().nodes())
            .map(|(id, _)| id)
            .find(|id| !before.contains(id))
            .unwrap();
        sources(editor, pasted)
    };
    assert_eq!(pasted_into(&mut editor, particles), [first, second]);
    let other = add_particle_scene(&mut editor);
    assert!(pasted_into(&mut editor, other).is_empty());
    drain_errors(&mut editor);
}

/// A toggle turned back on is the most recent change: it wins over the
/// rule that won before.
#[test]
fn a_toggle_turned_on_turns_the_others_off() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let click = place(&mut editor, particles, "click.clbbrick");
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    assert!(!drives_position(&editor, click));

    editor
        .run_command(SetPinValue {
            node: click,
            pin: SlotId::new("drive_position").unwrap(),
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
    let click = place(&mut editor, particles, "click.clbbrick");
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

/// A particle scene holding a spawner setting where its births start, and
/// another placing it: the pack, the spawner in its scene, and its host.
fn add_pack(editor: &mut TestEditor) -> (NodeId, NodeId, SceneId) {
    let packed = add_particle_scene(editor);
    let click = place(editor, packed, "click.clbbrick");
    let host = add_particle_scene(editor);
    let pack = editor.node(AddNode {
        placing: Placing::Pack(packed),
        place_at: PlaceAt::Free {
            scene: host,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    (pack, click, host)
}

/// A pack is one rule of its host, driving what its rules drive: placing an
/// Init rule setting where births start turns the pack's toggle off, in the
/// placing's undo entry, with a notice naming it - not its rule's, which is
/// its own scene's.
#[test]
fn placing_an_init_rule_beside_a_pack_turns_the_pack_s_toggle_off() {
    let mut editor = TestEditor::new();
    let (pack, click, host) = add_pack(&mut editor);
    let pins: Vec<SlotId> = (editor.document().node(pack).unwrap().payload)
        .drive_toggles()
        .into_iter()
        .map(|(_, pin, _)| pin)
        .collect();
    assert_eq!(pins, [SlotId::new("drive_position").unwrap()]);
    assert!(drives_position(&editor, pack));

    let sphere = place(&mut editor, host, "sphere.clbbrick");
    assert!(!drives_position(&editor, pack));
    assert!(drives_position(&editor, sphere));
    let label = (editor
        .document()
        .node(pack)
        .unwrap()
        .payload
        .instance_label())
    .to_owned();
    assert!(last_notice(&editor).contains(&label));
    assert!(drives_position(&editor, click));

    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert!(editor.document().node(sphere).is_none());
    assert!(drives_position(&editor, pack));
    drain_errors(&mut editor);
}

/// A pack holding a spawner is exclusive with its host's population through
/// its `enabled`, as a spawner is: enabling it disables the population.
#[test]
fn enabling_a_pack_holding_a_spawner_turns_the_population_off() {
    let mut editor = TestEditor::new();
    let (pack, _, host) = add_pack(&mut editor);
    let population = place_population(&mut editor, host);
    assert!(enabled(&editor, population));
    assert!(!enabled(&editor, pack));

    editor
        .run_command(SetEnabled {
            node: pack,
            enabled: true,
        })
        .unwrap();
    editor.settle();
    assert!(enabled(&editor, pack));
    assert!(!enabled(&editor, population));
    assert!(!last_notice(&editor).is_empty());
    drain_errors(&mut editor);
}

/// A pack runs in its host's system, of one dimension: a 3D particle scene is
/// not packed in a 2D one, which the nodes menu greys with why - placed as a
/// scene, it runs a system of its own, which may be of any dimension.
#[test]
fn a_particle_scene_of_another_dimension_is_no_pack() {
    let mut editor = TestEditor::new();
    editor.expect_errors_carrying::<ParticleHint>();
    editor
        .run_command(scene::Add {
            scene: NewScene::Particles {
                dimension: Dimension::Three,
            },
        })
        .unwrap();
    let three = editor.shown_scene();
    let host = add_particle_scene(&mut editor);
    let refused = editor.run_command(AddNode {
        placing: Placing::Pack(three),
        place_at: PlaceAt::Free {
            scene: host,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    assert!(matches!(refused, Ok(CommandCompletion::Unavailable { .. })));
    let placements = editor.document().placements();
    let may_place =
        |kind: UiNodeKind| (editor.document()).verify_may_place(host, &kind, &placements);
    let packed = may_place(UiNodeKind::pack(three));
    assert_eq!(packed.unwrap_err().kind(), utils::ErrorKind::User);
    may_place(UiNodeKind::Scene(PlacedScene::new(three))).unwrap();
}

/// A rule file changed on disk while the project is open is the most recent
/// change: its copy hot reloaded, what conflicts with its UiNodes is turned
/// off, off the undo history, and the user told.
#[test]
fn a_rule_file_update_introducing_a_conflict_resolves_it() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbbrick");
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    let changes_before = editor.document().own_change_count();
    let notices = editor.notices().len();

    let (entry, warnings) = rule_entry("spray.clbbrick", SPRAY_POSITIONED);
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
    editor.settle();
    assert!(drives_position(&editor, spray));
    assert!(!drives_position(&editor, sphere));
    assert_eq!(editor.notices().len(), notices + 1);
    // Changes of this session the project saves: it is modified.
    assert!(editor.document().own_change_count() > changes_before);
    drain_errors(&mut editor);
}

/// The conflicts a rule's update brings are settled from what the rule declares, in the update's
/// undo entry: one undo brings back the toggles it turned off, though its reflection lands later.
#[test]
fn an_undo_after_a_user_file_rule_update_restores_the_toggles_it_changed() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbbrick");
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    // Found when the project opens, the entry new to the library: offered, not taken.
    let (entry, warnings) = rule_entry("spray.clbbrick", SPRAY_POSITIONED);
    forget_library_files(&mut editor, [entry.location().clone()]);
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
    editor.settle();
    assert!(drives_position(&editor, sphere));
    let UiNodeKind::Rule(rule) = editor.document().node(spray).unwrap().payload.kind() else {
        panic!("a rule");
    };
    let copy = rule.entry.entry();

    editor
        .run_command(scene::UpdateFromOrigin { scene: copy })
        .unwrap();
    editor.settle();
    assert!(!drives_position(&editor, sphere));

    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert!(drives_position(&editor, sphere));
    drain_errors(&mut editor);
}

/// A rule's landing settles nothing: a toggle the user turned on while the rule edited before it
/// was being reflected stays on once its reflection lands.
#[test]
fn a_toggle_made_between_the_edit_and_the_landing_survives_the_landing() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbbrick");
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    let (entry, warnings) = rule_entry("spray.clbbrick", SPRAY_POSITIONED);
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
    assert!(!drives_position(&editor, sphere), "settled by the edit");

    // Run in the frame starting the rule's reflection, which lands on a later one.
    editor
        .run_command(SetPinValue {
            node: sphere,
            pin: SlotId::new("drive_position").unwrap(),
            value: Some(Value::Bool(BoolValue(true))),
        })
        .unwrap();
    editor.settle();
    assert!(drives_position(&editor, sphere));
    assert!(!drives_position(&editor, spray));
    drain_errors(&mut editor);
}

/// A rule's copy updated so that it becomes a spawner, which has no particle
/// to test, loses its filter in the update's undo entry, with a notice
/// naming it; undo brings both the rule and its filter back.
#[test]
fn a_rule_become_a_spawner_loses_its_filter_in_the_update_s_undo_entry() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    editor
        .run_command(SetFilter {
            node: sphere,
            sources: Vec::new(),
            condition: Some("age < 1.0".to_owned()),
        })
        .unwrap();
    editor.settle();
    let filter = |editor: &TestEditor| {
        let node = editor.document().node(sphere).unwrap();
        node.payload.filter().clone()
    };
    let notices = editor.notices().len();

    // Found when the project opens, the entry new to the library: offered, not taken.
    let (entry, warnings) = rule_entry("sphere.clbbrick", SPRAY);
    forget_library_files(&mut editor, [entry.location().clone()]);
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
    editor.settle();
    let UiNodeKind::Rule(rule) = editor.document().node(sphere).unwrap().payload.kind() else {
        panic!("a rule");
    };
    let copy = rule.entry.entry();
    editor
        .run_command(scene::UpdateFromOrigin { scene: copy })
        .unwrap();
    editor.settle();
    assert!(filter(&editor).lets_every_particle_pass());
    assert_eq!(editor.notices().len(), notices + 1);
    let label = (editor.document().node(sphere).unwrap().payload).instance_label();
    assert!(last_notice(&editor).contains(label));

    editor.run_command(history::Undo).unwrap();
    editor.settle();
    assert_eq!(filter(&editor).condition.as_deref(), Some("age < 1.0"));
    assert!(
        editor.document().takes_a_filter(sphere),
        "its rule spawns nothing again"
    );
    drain_errors(&mut editor);
}

/// A rule's `drive_<role>` toggle and its being enabled are compiled into
/// its scene: changing one recompiles, a plain value does not.
#[test]
fn a_toggle_recompiles_and_a_value_does_not() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbbrick");
    let key = |editor: &TestEditor| editor.document().compiled_scene_key(particles).unwrap();
    let before = key(&editor);

    editor
        .run_command(SetPinValue {
            node: spray,
            pin: SlotId::new("speed").unwrap(),
            value: Some(Value::Number(NumberValue(3.0))),
        })
        .unwrap();
    assert_eq!(key(&editor), before);

    editor
        .run_command(SetPinValue {
            node: spray,
            pin: SlotId::new("drive_velocity").unwrap(),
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
    let click = place(&mut editor, particles, "click.clbbrick");
    let sphere = (editor.scene_library())
        .find(&entry_id("sphere.clbbrick"))
        .and_then(|entry| Some(entry.rule()?.declaration.clone()))
        .unwrap();
    let turns_off = editor
        .document()
        .placing_rule(particles, &sphere)
        .unwrap()
        .turns_off;
    assert_eq!(turns_off.len(), 1);
    assert!(drives_position(&editor, click), "nothing turned off yet");
    let kill = (editor.scene_library())
        .find(&entry_id("kill_old.clbbrick"))
        .and_then(|entry| Some(entry.rule()?.declaration.clone()))
        .unwrap();
    assert_eq!(
        (editor.document().placing_rule(particles, &kill))
            .unwrap()
            .turns_off,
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
    open_nodes_menu(&mut editor, None);
    // A tooltip shows at once, the pointer moving or not.
    (editor.ui().ctx).all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    // In the first row, in view.
    editor.ui().get_by_label("click").hover();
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
    let sized = place(&mut editor, particles, "sized.clbbrick");
    assert_eq!(disabled_spin_buttons(&editor), 0);

    editor
        .run_command(SetPinValue {
            node: sized,
            pin: SlotId::new("drive_size").unwrap(),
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

/// A pool whose spawner sets no position gets a hint, and one whose
/// particles live forever (Never Die) and which nothing kills another; an
/// Init rule setting where newborns start and a kill rule clear them.
#[test]
fn the_hints_appear_and_clear() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place(&mut editor, particles, "spray.clbbrick");
    assert_eq!(hints(&editor), [ParticleHint::NothingInitializesPosition]);
    place(&mut editor, particles, "never_die.clbbrick");
    assert_eq!(
        hints(&editor),
        [
            ParticleHint::NothingInitializesPosition,
            ParticleHint::ParticlesNeverDie
        ]
    );

    place(&mut editor, particles, "sphere.clbbrick");
    assert_eq!(hints(&editor), [ParticleHint::ParticlesNeverDie]);
    place(&mut editor, particles, "kill_old.clbbrick");
    assert_eq!(hints(&editor), []);
    drain_errors(&mut editor);
}

/// A rule file dropped on the canvas is placed like a rule from the menu:
/// the most recent change, winning over what conflicts with it.
#[test]
fn a_rule_file_dropped_on_the_canvas_turns_off_what_conflicts() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join("click.clbbrick");
    std::fs::write(&path, CLICK).unwrap();
    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene: particles,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
    assert!(!drives_position(&editor, sphere));
    assert!(!last_notice(&editor).is_empty());
    drain_errors(&mut editor);
}

/// A rule placed on the loose end of a wire wins as one placed from the
/// menu, once its wire is made.
#[test]
fn a_rule_completing_a_wire_turns_off_what_conflicts() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let click = place(&mut editor, particles, "click.clbbrick");
    let value = editor.node(AddNode {
        placing: Placing::Intrinsic("value.number".to_owned()),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.node(AddNode {
        placing: entry_id("sphere.clbbrick").into(),
        place_at: PlaceAt::CompletingWire {
            dangling: DanglingWire::FromOutput(OutPin {
                node: value,
                output: output_id(GRAPH_UI_NODE_PIN),
            }),
            top_left: Pos2::new(300.0, 0.0),
        },
        input: None,
    });
    editor.settle();
    assert!(!drives_position(&editor, click));
    drain_errors(&mut editor);
}

/// A new table in `particles`, its column `at` a Vector2 playing the
/// particles' position, wired into a population: answers the population.
fn positioned_table_into_a_population(editor: &mut TestEditor, particles: SceneId) -> NodeId {
    let CommandCompletion::Done(CommandOutput::Json(answer)) = editor
        .run_command(table::New {
            place_at: Some(PlaceAt::Free {
                scene: particles,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap()
    else {
        panic!("a new table answers its scene");
    };
    let table: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    editor
        .run_command(table::AddColumn {
            scene: Some(table),
            name: "at".to_owned(),
            value_type: ValueType::Vector2,
            alpha: None,
        })
        .unwrap();
    editor
        .run_command(table::SetColumn {
            scene: table,
            column: SlotId::new("at").unwrap(),
            name: "at".to_owned(),
            value_type: ValueType::Vector2,
            alpha: None,
            role: Some(slots::Role::Element(ElementRole::Position)),
        })
        .unwrap();
    let table_node = (editor.document().nodes())
        .find(|(_, node)| node.payload.scene() == Some(table))
        .map(|(id, _)| id)
        .unwrap();
    let population = place_population(editor, particles);
    editor
        .run_command(Connect {
            from: OutPin {
                node: table_node,
                output: output_id("table"),
            },
            to: InPin {
                node: population,
                input: input_id(GRAPH_UI_NODE_PIN),
            },
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    population
}

/// A column of the population's Table is where its attribute starts: an
/// Init rule setting that attribute writes over it, no conflict, nothing
/// turned off - and said, on the population and on the menu's hover.
#[test]
fn an_init_rule_overrides_the_table_s_column_and_says_so() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let population = positioned_table_into_a_population(&mut editor, particles);
    let sphere_rule = (editor.scene_library())
        .find(&entry_id("sphere.clbbrick"))
        .and_then(|entry| Some(entry.rule()?.declaration.clone()))
        .unwrap();
    let placing = editor
        .document()
        .placing_rule(particles, &sphere_rule)
        .unwrap();
    assert!(placing.turns_off.is_empty());
    assert_eq!(placing.overrides.len(), 1);
    assert!(placing.overrides[0].contains("at"));

    let notices = editor.notices().len();
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    assert_eq!(editor.notices().len(), notices, "nothing turned off");
    assert!(enabled(&editor, population) && drives_position(&editor, sphere));
    let overridden = editor.document().overridden_columns(particles);
    assert_eq!(overridden.len(), 1);
    assert_eq!(overridden[0].ui_node, population);
    assert_eq!(overridden[0].rule, sphere);
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
    drain_errors(&mut editor);
}

/// The population's Inspector says which column a rule overrides, working
/// it out again only once the scene changed: a frame where nothing did
/// builds no graph of it.
#[test]
fn the_inspector_says_an_override_without_projecting_the_scene_every_frame() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let population = positioned_table_into_a_population(&mut editor, particles);
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([population]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    editor.settle();
    let says_it = |editor: &TestEditor| {
        (editor.ui())
            .query_by_label_contains("is overridden by")
            .is_some()
    };
    assert!(says_it(&editor));
    let built = editor.document().ui_graphs_built();
    for _ in 0..5 {
        editor.step();
    }
    assert_eq!(editor.document().ui_graphs_built(), built);

    editor
        .run_command(SetEnabled {
            node: sphere,
            enabled: false,
        })
        .unwrap();
    editor.settle();
    assert!(!says_it(&editor));
    drain_errors(&mut editor);
}

/// A toggle recompiles the particle scene the preview shows whole, nothing
/// inspected: the compile key it starts from moves.
#[test]
fn a_toggle_recompiles_the_shown_particle_scene() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place(&mut editor, particles, "spray.clbbrick");
    editor.settle();
    let before = editor.last_compiled_scene_key();
    assert!(before.is_some());
    editor
        .run_command(SetPinValue {
            node: spray,
            pin: SlotId::new("drive_velocity").unwrap(),
            value: Some(Value::Bool(BoolValue(false))),
        })
        .unwrap();
    editor.settle();
    let after = editor.last_compiled_scene_key();
    assert_ne!(after, before);
    assert_eq!(after, editor.document().compiled_scene_key(particles).ok());
    drain_errors(&mut editor);
}

/// Steps the preview `frames` times, and answers the runs of its states.
fn runs_after(editor: &mut TestEditor, frames: usize) -> Vec<runtime::Key> {
    for _ in 0..frames {
        editor.step();
    }
    editor.state_runs()
}

/// The particles of a running scene are kept by what changes no code -
/// relabelling a UiNode, moving one - and seeded again by what changes the
/// code seeding them: the Init rule's file edited (`275-State Seeds.md`).
#[test]
fn relabelling_and_moving_keep_the_particles_and_editing_the_init_rule_resets_them() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    positioned_table_into_a_population(&mut editor, particles);
    let sphere = place(&mut editor, particles, "sphere.clbbrick");
    let gravity = place(&mut editor, particles, "gravity.clbbrick");
    let strength = editor.node(AddNode {
        placing: Placing::Intrinsic("value.number".to_owned()),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor
        .run_command(Connect {
            from: OutPin {
                node: strength,
                output: output_id(GRAPH_UI_NODE_PIN),
            },
            to: InPin {
                node: gravity,
                input: input_id("strength"),
            },
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    let running = runs_after(&mut editor, 3);
    assert!(!running.is_empty(), "the particles have states");

    editor
        .run_command(SetLabel {
            node: strength,
            label: "pull".to_owned(),
        })
        .unwrap();
    editor.settle();
    assert_eq!(runs_after(&mut editor, 2), running, "relabelled");

    editor
        .run_command(MoveNodes {
            moves: vec![NodeMove {
                id: sphere,
                to: Pos2::new(500.0, 500.0),
            }],
        })
        .unwrap();
    editor.settle();
    assert_eq!(runs_after(&mut editor, 2), running, "moved");

    let (entry, warnings) = rule_entry("sphere.clbbrick", SPHERE_FARTHER);
    editor.apply_library_reload(
        vec![LibraryFileChange::Upsert {
            entry: Box::new(entry),
            warnings,
        }],
        None,
    );
    editor.settle();
    assert_ne!(runs_after(&mut editor, 2), running, "the Init rule edited");
    drain_errors(&mut editor);
}

/// A rule's attribute icon turns what it drives off, and its eye leaves it
/// out of the system: the toggles the canvas and the Inspector show.
#[test]
fn a_rule_s_icons_toggle_what_it_drives_and_whether_it_takes_part() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let rule = place(&mut editor, particles, "sphere.clbbrick");
    assert!(drives_position(&editor, rule) && enabled(&editor, rule));
    let payload = &editor.document().node(rule).unwrap().payload;
    assert_eq!(Family::of_node(payload), Family::Particles);
    let click = |editor: &mut TestEditor, label: &str| {
        let toggle = editor
            .ui()
            .query_all_by_label_contains(label)
            .next()
            .unwrap();
        // Through AccessKit: the canvas draws in a transformed layer.
        toggle.click_accesskit();
        editor.settle();
    };
    click(&mut editor, "Drive Position");
    assert!(!drives_position(&editor, rule));
    click(&mut editor, "Enabled");
    assert!(!enabled(&editor, rule));
    // A rule alone makes no particles, which the scene's compile reports.
    while editor.take_error().is_some() {}
}

/// A particle scene placed in a graph scene runs as a whole system: its
/// UiNode shows the attributes its system drives, read-only, since they are
/// set inside the scene.
#[test]
fn a_particle_scene_in_a_graph_scene_shows_what_its_system_drives_read_only() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    let click = place(&mut editor, particles, "click.clbbrick");
    editor.run_command(scene::Show { scene: graph }).unwrap();
    let system = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(particles)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    let driven = |editor: &TestEditor| {
        let payload = &editor.document().node(system).unwrap().payload;
        assert!(payload.drive_toggles().is_empty(), "nothing to edit here");
        payload
            .roles_driven_inside(editor.document().entries())
            .to_vec()
    };
    assert_eq!(driven(&editor), [ElementRole::Position]);

    let icon = editor
        .ui()
        .query_all_by_label_contains("Drive Position")
        .next()
        .unwrap();
    assert!(icon.accesskit_node().is_disabled());
    // Through AccessKit: the canvas draws in a transformed layer.
    icon.click_accesskit();
    editor.settle();
    assert_eq!(driven(&editor), [ElementRole::Position]);
    assert!(drives_position(&editor, click));
    drain_errors(&mut editor);
}
