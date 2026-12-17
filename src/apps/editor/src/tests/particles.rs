//! The particle scene: made from "new scene", holding the particle rules a
//! node graph may not - from the menu or dropped as files - saved, reopened
//! and exported, its rules' copies updated from the library, its renderer
//! drawing its particles unwired, and with no renderer placed, the sprites
//! drawing them by default; an Event of a rule triggered from the Inspector.

use super::preview::export;
use super::{
    built_in, forget_library_files, is_shown, load_shipped_entries, open_nodes_menu, reload_entry,
    reload_rule_file, replaced,
};
use crate::command::commands::graph::{self, AddNode};
use crate::command::commands::render::{self, RequestedSize};
use crate::command::commands::runtime::ReadCounters;
use crate::command::commands::scene::NewScene;
use crate::command::commands::{Placing, SceneToRun, debug_options};
use crate::command::commands::{canvas, history, project, scene, table};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::output_ui_node_pin;
use crate::document::test_support::input_ui_node_pin;
use crate::document::test_support::{
    SPRAY as SPRAY_TEXT, SPRAY_SIZED, entry_id, location, rule_entry,
};
use crate::document::{
    HeldBy, NodeId, PinKind, PlacementAt, PortableNode, PortableNodes, SceneId, StoredKind,
    TableAt, input_id, output_id,
};
use crate::errors::StatusKey;
use crate::placeable;
use crate::placeable::PlaceAt;
use crate::test_harness::TestEditor;
use crate::type_look::Family;
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::ui_graph::{MIN_RATE_INPUT, ParticleHint, ParticleRole};
use coollab_formats::{AuthoredSceneKind, GRAPH_UI_NODE_PIN, InputDeclaration, PlacedAs};
use coollab_scenes::LibraryEntry;
use egui::{Key, Pos2};
use egui_kittest::kittest::Queryable;
use egui_noodle::{InPin, OutPin};
use image::GenericImageView;
use scene_format::Placed;
use slots::Archetype;
use slots::LibraryEntryId;
use slots::prelude::{FrequencyValue, Value};
use slots::{EditingSpec, ElementRole, SlotId, SlotPath, SlotType, ValueType};
use std::collections::BTreeSet;

pub(super) const SPRAY: &str = "spray.clbbrick";

/// A particle scene shown, its hints expected whenever they come.
pub(super) fn add_particle_scene(editor: &mut TestEditor) -> SceneId {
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

pub(super) fn place_spray(editor: &mut TestEditor, scene: SceneId) -> NodeId {
    place_rule(editor, scene, SPRAY)
}

/// The rule of the library file `file`, placed in `scene`.
fn place_rule(editor: &mut TestEditor, scene: SceneId, file: &str) -> NodeId {
    let rule = editor.node(AddNode {
        placing: entry_id(file).into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    rule
}

/// Whether the preview, exported, shows anything but black.
fn shows_a_particle(editor: &mut TestEditor) -> bool {
    export(editor, 400, 300)
        .pixels()
        .any(|pixel| pixel.0[..3].iter().any(|channel| *channel > 0))
}

pub(super) fn input_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    (editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .derived()
        .scene_inputs())
    .map(|slot| slot.contract.id.to_string())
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
    assert!(
        document
            .node(spray)
            .unwrap()
            .payload
            .node
            .kind()
            .rule()
            .is_some()
    );
    assert_eq!(document.authored_scene_count(), 2);
}

/// A particle scene's particles are disks until set otherwise: setting their shape recompiles
/// the scene, undoes, and holds across a restart.
#[test]
fn the_particles_shape_recompiles_and_holds_across_a_restart() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let shape = |editor: &TestEditor| {
        (editor.document().scene(particles))
            .and_then(|scene| scene.particle_settings())
            .unwrap()
            .shape
    };
    let key = |editor: &TestEditor| editor.document().compiled_scene_key(particles).unwrap();
    assert_eq!(shape(&editor), ParticleShape::Disk);
    let before = key(&editor);

    editor
        .run_command(scene::SetParticleShape {
            scene: particles,
            shape: ParticleShape::Square,
        })
        .unwrap();
    assert_eq!(shape(&editor), ParticleShape::Square);
    assert_ne!(key(&editor), before);
    editor.run_command(history::Undo).unwrap();
    assert_eq!(shape(&editor), ParticleShape::Disk);
    editor.run_command(history::Redo).unwrap();

    let editor = editor.restart();
    assert_eq!(shape(&editor), ParticleShape::Square);
}

#[test]
fn a_placed_rule_is_named_without_its_extension() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);
    let document = editor.document();
    let name = document
        .node(spray)
        .unwrap()
        .payload
        .name(document.entries());
    assert_eq!(name, "spray");
}

/// A rule's tile shows in the nodes menu of a particle scene only.
#[test]
fn the_nodes_menu_offers_rules_only_in_a_particle_scene() {
    let mut editor = TestEditor::new();
    let open = |editor: &mut TestEditor| open_nodes_menu(editor, None);
    open(&mut editor);
    assert!(is_shown(&editor, "generator"));
    assert!(!is_shown(&editor, "spray"));
    editor.ui().key_press(Key::Escape);
    editor.settle();

    add_particle_scene(&mut editor);
    open(&mut editor);
    assert!(is_shown(&editor, "spray"));
}

/// Every rule we ship is offered in a particle scene's nodes menu, by its file's name without
/// the extension.
#[test]
fn the_nodes_menu_offers_the_shipped_rules_in_a_particle_scene() {
    let mut editor = TestEditor::new();
    let names: Vec<String> = (load_shipped_particle_rules(&mut editor).into_iter())
        .map(|(name, _)| name)
        .collect();
    assert!(names.len() >= 20, "{names:?}");
    add_particle_scene(&mut editor);
    open_nodes_menu(&mut editor, None);
    for name in &names {
        assert!(is_shown(&editor, name), "{name}");
    }
}

/// Never Die and Init Lifetime both set a newborn's lifetime: placing one beside the other turns
/// the other's off, which hovering it in the nodes menu says.
#[test]
fn never_die_and_init_lifetime_turn_each_other_off() {
    let mut editor = TestEditor::new();
    let shipped = load_shipped_particle_rules(&mut editor);
    let named = |name: &str| {
        (shipped.iter())
            .find(|(shipped_name, _)| shipped_name == name)
            .map(|(_, id)| id.clone())
            .unwrap()
    };
    let particles = add_particle_scene(&mut editor);
    editor.node(AddNode {
        placing: named("Spawn at Rate").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    for (placed, placing) in [
        ("Init Lifetime", "Never Die"),
        ("Never Die", "Init Lifetime"),
    ] {
        let node = editor.node(AddNode {
            placing: named(placed).into(),
            place_at: PlaceAt::Free {
                scene: particles,
                top_left: Pos2::ZERO,
            },
            input: None,
        });
        editor.settle();
        let rule = (editor.scene_library().find(&named(placing)))
            .and_then(|entry| Some(entry.rule()?.declaration.clone()))
            .unwrap();
        let turns_off = (editor.document().placing_rule(particles, &rule).unwrap()).turns_off;
        assert!(!turns_off.is_empty(), "placing {placing} beside {placed}");
        editor
            .run_command(graph::Delete {
                nodes: vec![node],
                wires: Vec::new(),
                reconnections: Vec::new(),
            })
            .unwrap();
        editor.settle();
    }
}

/// The shipped rules reading a shape list the shipped Disk and Square for it, though the
/// parameter their shape is called with is not named as the shapes name theirs: a function is
/// fitted by its parameters' positions, never their ids.
#[test]
fn the_shape_of_a_shipped_rule_lists_the_shipped_shapes() {
    let mut editor = TestEditor::new();
    let shipped = load_shipped_bricks(&mut editor, |_| true);
    let named = |name: &str| {
        (shipped.iter())
            .find(|(shipped_name, _)| shipped_name == name)
            .map(|(_, id)| id.clone())
            .unwrap()
    };
    let particles = add_particle_scene(&mut editor);
    // A system without a spawner does not compile.
    editor.node(AddNode {
        placing: named("Spawn at Rate").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    for rule in ["Attractor to an SDF", "Constrain to an SDF"] {
        let node = editor.node(AddNode {
            placing: named(rule).into(),
            place_at: PlaceAt::Free {
                scene: particles,
                top_left: Pos2::ZERO,
            },
            input: None,
        });
        editor.settle();
        let shape = (editor.document())
            .function_input(node, &SlotId::new("shape").unwrap())
            .unwrap();
        let listed: Vec<String> = (shape.fitting_scenes(editor.document(), editor.scene_library()))
            .into_iter()
            .map(|scene| scene.name)
            .collect();
        assert!(
            listed.contains(&"Disk".to_owned()) && listed.contains(&"Square".to_owned()),
            "{rule}: {listed:?}"
        );
    }
}

/// Every rule we ship, read into the editor's library with the modules they import: their names
/// and their ids.
fn load_shipped_particle_rules(editor: &mut TestEditor) -> Vec<(String, LibraryEntryId)> {
    load_shipped_bricks(editor, |entry| {
        entry.to_place().is_ok_and(|to_place| to_place.is_rule())
    })
}

/// The Bricks we ship that `keep` keeps, read into the editor's library with every module we
/// ship: their names and their ids.
fn load_shipped_bricks(
    editor: &mut TestEditor,
    keep: impl Fn(&LibraryEntry) -> bool,
) -> Vec<(String, LibraryEntryId)> {
    load_shipped_entries(editor, |entry| {
        entry.location().to_string().ends_with(".clbbrick") && keep(entry)
    })
}

/// A node graph places no rule none of whose outputs it wires, a spawner: it would compute
/// nothing there.
#[test]
fn a_node_graph_refuses_a_rule_it_wires_no_output_of() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let graph = editor.shown_scene();
    let placed = editor.try_run_command(AddNode {
        placing: entry_id(SPRAY).into(),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    assert!(
        !matches!(placed, Ok(CommandCompletion::Done(_))),
        "{placed:?}"
    );
    assert_eq!(editor.shown_graph().nodes().count(), 0);
}

/// A rule file found edited in the library when the project opens is offered
/// as an update of its copy, and the UiNode placing it takes the pins of the
/// new version once it is accepted.
#[test]
fn an_edited_rule_file_updates_its_copy() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);

    let (entry, warnings) = rule_entry(SPRAY, SPRAY_SIZED);
    // Found when the project opens: the entry new to the library.
    forget_library_files(&mut editor, [entry.location().clone()]);
    reload_entry(&mut editor, (entry, warnings));
    editor.settle();
    assert_eq!(input_names(&editor, spray), ["speed", "drive_velocity"]);

    let Some(copy) = editor
        .document()
        .node(spray)
        .unwrap()
        .payload
        .node
        .kind()
        .rule()
    else {
        panic!("a rule");
    };
    editor
        .run_command(scene::UpdateFromOrigin { scene: copy })
        .unwrap();
    editor.settle();
    assert_eq!(
        input_names(&editor, spray),
        ["speed", "size", "drive_velocity", "drive_size"]
    );
}

/// Drops the rule file `spray.clbbrick` on the canvas of `scene`.
fn drop_spray_file(editor: &mut TestEditor, scene: SceneId) {
    let picked = tempfile::tempdir().unwrap();
    let path = picked.path().join(SPRAY);
    std::fs::write(&path, SPRAY_TEXT).unwrap();
    editor
        .run_command(project::Import {
            paths: vec![path],
            large_files: None,
            place_at: Some(PlaceAt::Free {
                scene,
                top_left: Pos2::ZERO,
            }),
        })
        .unwrap();
    editor.settle();
}

/// A rule file dropped on the canvas of a particle scene is placed as a
/// rule, its pins its inputs.
#[test]
fn a_rule_file_dropped_on_a_particle_scene_places_a_rule() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    drop_spray_file(&mut editor, particles);
    let document = editor.document();
    // The renderer the scene places while it places none is held off its canvas.
    let [(rule, node)] = (document.scene_graph(particles).unwrap().nodes()).collect::<Vec<_>>()[..]
    else {
        panic!("not one node");
    };
    assert!(node.payload.node.kind().rule().is_some());
    assert_eq!(input_names(&editor, rule), ["speed", "drive_velocity"]);
}

/// Dropped on a node graph, which wires none of its outputs, it is refused.
#[test]
fn a_rule_file_dropped_on_a_node_graph_is_refused() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let graph = editor.shown_scene();
    drop_spray_file(&mut editor, graph);
    assert!(editor.take_error().is_some());
    assert_eq!(editor.shown_graph().nodes().count(), 0);
}

/// A fresh particle scene makes no particles yet: the preview shows a hint,
/// never an error.
#[test]
fn an_empty_particle_scene_compiles_nothing_and_errs_nothing() {
    let mut editor = TestEditor::new();
    add_particle_scene(&mut editor);
    editor.settle();
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
}

/// Inside a particle scene, a renderer draws the scene's particles: its
/// input of them is drawn as an inherited one, which takes no number, and
/// the preview, the whole scene, shows its spray animating, with no error.
#[test]
fn a_renderer_in_a_particle_scene_draws_its_particles_unwired() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let sprites = editor.node(AddNode {
        placing: built_in("particles.sprites").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let number = editor.node(AddNode {
        placing: Placing::Intrinsic("input.number".to_owned()),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });

    let pins = editor
        .document()
        .node(sprites)
        .unwrap()
        .payload
        .derived()
        .input_pins();
    let drawn = pins
        .iter()
        .find(|pin| pin.path.slot.as_str() == "particles");
    assert_eq!(drawn.map(|pin| pin.kind), Some(PinKind::Inherited));
    let refused = editor.try_run_command(graph::Connect {
        from: input_ui_node_pin(number),
        to: InPin {
            node: sprites,
            input: input_id("particles"),
        },
        quick_fix: None,
    });
    assert!(matches!(refused, Ok(CommandCompletion::Unavailable { .. })));

    editor.settle();
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
}

/// A Table wired into a renderer's particles input makes it an ordinary
/// UiNode drawing that Table: the wire is accepted, and the scene still
/// compiles, drawn by its implicit sprites.
#[test]
fn a_wire_into_a_renderer_s_particles_input_is_accepted() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let sprites = editor.node(AddNode {
        placing: built_in("particles.sprites").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let table = new_table_of_positions(&mut editor, particles);
    let wire = graph::Connect {
        from: OutPin {
            node: table,
            output: output_id("table"),
        },
        to: InPin {
            node: sprites,
            input: input_id("particles"),
        },
        quick_fix: None,
    };
    editor.run_command(wire).unwrap();
    let wired = (editor
        .document()
        .scene_graph(particles)
        .unwrap()
        .wires()
        .iter())
    .any(|wire| wire.from.node == table && wire.to.node == sprites);
    assert!(wired);
    editor.settle();
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
}

/// A pool, whose readback of its counters follows its states, exports and
/// renders: both render a fork of the preview's simulation, which does not
/// step on, so the readback they await keeps its key.
#[test]
fn a_pool_exports_and_renders() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    editor.node(AddNode {
        placing: built_in("particles.sprites").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    for _ in 0..4 {
        editor.step();
    }
    assert_eq!(export(&mut editor, 8, 6).dimensions(), (8, 6));
    let CommandOutput::Image(png) = editor
        .run_command(render::Image {
            size: RequestedSize {
                width: 5,
                height: 7,
            },
        })
        .unwrap()
    else {
        panic!("a render answers an image");
    };
    assert_eq!(image::load_from_memory(&png).unwrap().dimensions(), (5, 7));
}

/// An Event input read from the value store, unwired, is triggered by its button in the Inspector:
/// read triggered by one step of the preview alone, Spawn Burst's `burst` - its default function
/// taken out - bursts its particles where nothing was before. Pixels, as below.
#[test]
fn the_inspector_button_triggers_an_event_for_one_step() {
    const SPAWN_BURST: &str = "Particles/Spawn Burst on Event.clbbrick";
    let mut editor = TestEditor::new();
    let text = replaced(
        include_str!("../../res/Library/Particles/Spawn Burst on Event.clbbrick"),
        r#", widget: "function", default: "coollab::events.on_first_frame""#,
        "",
    );
    reload_entry(&mut editor, rule_entry(SPAWN_BURST, &text));
    let particles = add_particle_scene(&mut editor);
    let burst = place_rule(&mut editor, particles, SPAWN_BURST);
    assert!(
        !shows_a_particle(&mut editor),
        "particles before the trigger"
    );

    editor.ui().get_by_label("Trigger").click();
    // The frame running the click, then the steps reading its trigger.
    editor.step();
    let mut steps_triggered = 0;
    for _ in 0..4 {
        editor.step();
        if let Some(Value::Event(event)) = editor.slot_value_read(burst, "burst")
            && event.triggered()
        {
            steps_triggered += 1;
        }
    }
    assert_eq!(steps_triggered, 1);
    assert!(
        shows_a_particle(&mut editor),
        "no particle after the trigger"
    );
}

/// Spawn Burst on Event's `burst` left unwired bursts once at the start: its picker places On
/// First Frame, which fires on the first step it runs. Pixels, against `guidelines/editor.md`'s
/// "assert logical facts", on purpose: the particles live in a GPU buffer, only observable in what
/// it renders.
#[test]
fn spawn_burst_bursts_at_the_start() {
    const SPAWN_BURST: &str = "Particles/Spawn Burst on Event.clbbrick";
    let mut editor = TestEditor::new();
    reload_entry(
        &mut editor,
        rule_entry(
            SPAWN_BURST,
            include_str!("../../res/Library/Particles/Spawn Burst on Event.clbbrick"),
        ),
    );
    let particles = add_particle_scene(&mut editor);
    place_rule(&mut editor, particles, SPAWN_BURST);
    for _ in 0..2 {
        editor.step();
    }
    assert!(
        shows_a_particle(&mut editor),
        "no particle burst at the start"
    );
}

/// Spawn from Image, placed with nothing wired into it, scatters its particles over its default
/// image at the start, its event left to On First Frame.
#[test]
fn spawn_from_image_scatters_particles_at_the_start() {
    const SPAWN_FROM_IMAGE: &str = "Particles/Spawn from Image.clbbrick";
    let mut editor = TestEditor::new();
    // The whole shipped library, so that a broken entry in it fails this test too.
    load_shipped_entries(&mut editor, |entry| {
        entry.location() == &location(SPAWN_FROM_IMAGE)
    });
    let particles = add_particle_scene(&mut editor);
    place_rule(&mut editor, particles, SPAWN_FROM_IMAGE);
    for _ in 0..2 {
        editor.step();
    }
    assert!(editor.errors.status(&StatusKey::Compile).is_none());
    assert!(
        shows_a_particle(&mut editor),
        "no particle scattered at the start"
    );
}

/// A particle scene is placed in a node graph, or in another particle scene
/// as a scene or, of its dimension, as a pack - never in one it places,
/// which the menu does not offer and placing is unavailable for. Its spray
/// makes it load, as only a scene that loads is offered.
#[test]
fn a_particle_scene_is_placed_in_another_as_a_scene_or_a_pack_but_never_in_one_it_places() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let first = add_particle_scene(&mut editor);
    place_spray(&mut editor, first);
    let second = add_particle_scene(&mut editor);
    place_spray(&mut editor, second);
    let offered = |editor: &TestEditor, placing: Placing, into: SceneId| {
        (placeable::entries(editor.document(), editor.scene_library(), into).iter())
            .any(|entry| entry.placing == placing && entry.placeable_here.is_ok())
    };
    let as_scene = |scene| Placing::Scene(SceneToRun::Scene(scene));
    assert!(offered(&editor, as_scene(first), graph));
    assert!(!offered(&editor, Placing::Pack(first), graph));
    assert!(offered(&editor, as_scene(first), second));
    assert!(offered(&editor, Placing::Pack(first), second));
    let role_of = |editor: &mut TestEditor, placing: Placing| {
        let node = editor.node(AddNode {
            placing,
            place_at: PlaceAt::Free {
                scene: second,
                top_left: Pos2::ZERO,
            },
            input: None,
        });
        editor.settle();
        (editor.document().node(node).unwrap().payload)
            .derived()
            .particle_role()
            .clone()
    };
    assert!(matches!(
        role_of(&mut editor, Placing::Pack(first)),
        ParticleRole::Pack(())
    ));
    assert!(matches!(
        role_of(&mut editor, as_scene(first)),
        ParticleRole::Ordinary
    ));
    assert!(!offered(&editor, as_scene(second), first));
    assert!(!offered(&editor, Placing::Pack(second), first));
    let placed = editor.try_run_command(AddNode {
        placing: Placing::Pack(second),
        place_at: PlaceAt::Free {
            scene: first,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    assert!(matches!(placed, Ok(CommandCompletion::Unavailable { .. })));
}

/// A particle scene declares its minimum rate by itself: an Input UiNode
/// added to it is minted another id.
#[test]
fn an_input_is_never_minted_the_id_of_the_minimum_rate() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let input = StoredKind::Input(InputDeclaration {
        id: SlotId::new(MIN_RATE_INPUT).unwrap(),
        label: MIN_RATE_INPUT.to_owned(),
        slot_type: SlotType::single(ValueType::Frequency),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    });
    let minted = (editor.document()).with_slot_id_free_in(particles, input);
    assert_ne!(minted.slot_id().map(SlotId::as_str), Some(MIN_RATE_INPUT));
}

/// A rule file edited while the project is open is hot reloaded: the
/// UiNode placing it takes the new pins, nothing offered.
#[test]
fn an_edited_rule_file_is_hot_reloaded() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    let spray = place_spray(&mut editor, particles);

    reload_rule_file(&mut editor, SPRAY, SPRAY_SIZED);
    editor.settle();
    assert_eq!(
        input_names(&editor, spray),
        ["speed", "size", "drive_velocity", "drive_size"]
    );
}

/// Exported to a `.coollab-scene` and imported into another project, a
/// particle scene is still one, holding its rule.
#[test]
fn an_exported_particle_scene_is_imported_as_one() {
    let mut editor = TestEditor::new();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("spray.coollab-scene");
    editor
        .run_command(scene::Export {
            scene: particles,
            path: path.clone(),
        })
        .unwrap();

    editor.run_command(project::New).unwrap();
    editor.run_command(scene::Import { path }).unwrap();
    editor.settle();
    let document = editor.document();
    let (imported, _, _) = (document.authored_scenes())
        .find(|(_, scene, _)| scene.authored_kind() == Some(AuthoredSceneKind::Particles))
        .unwrap();
    let held = (document.nodes()).find(|(id, _)| document.scene_of(*id) == Some(imported));
    assert!(held.is_some_and(|(_, node)| node.payload.node.kind().rule().is_some()));
}

/// A render error is located on the UiNode whose call failed, as a compile
/// error is: a particle scene placed, its call failing by `fault.call_error`.
#[test]
fn a_render_error_is_located_on_its_node() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let placed = place_particles_previewed(&mut editor, graph, particles);
    fail_every_call(&mut editor);
    for _ in 0..4 {
        editor.step();
    }
    let status = editor
        .errors
        .status(&StatusKey::Render)
        .expect("a render error");
    assert_eq!(status.nodes(), [placed]);
    while editor.take_error().is_some() {}
}

/// A render warning raised inside a placed scene is located on the UiNode
/// placing it: a particle scene's minimum rate so high a live frame caps
/// its substeps.
#[test]
fn a_render_warning_is_located_on_its_node() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let placed = place_particles_previewed(&mut editor, graph, particles);
    set_min_rate(&mut editor, placed, 1_000_000.0);
    for _ in 0..4 {
        editor.step();
    }
    let status = editor
        .errors
        .status(&StatusKey::RenderWarning)
        .expect("a render warning");
    assert_eq!(status.nodes(), [placed]);
    while editor.take_error().is_some() {}
}

/// A pool growing past the room the GPU has stops there, warned, instead of
/// running out of memory: a spray of many particles a frame, none dying,
/// under `cache.tiny_budget` (report 2026-12-09-6cbd7d58).
#[test]
fn a_pool_stops_growing_at_the_gpu_budget() {
    let mut editor = TestEditor::new();
    editor
        .run_command(debug_options::Set::switch("cache.tiny_budget", true))
        .unwrap();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    reload_rule_file(
        &mut editor,
        SPRAY,
        &replaced(SPRAY_TEXT, "return 2u;", "return 100000u;"),
    );
    place_particles_previewed(&mut editor, graph, particles);
    for _ in 0..12 {
        editor.step();
    }
    assert!(editor.errors.status(&StatusKey::Render).is_none());
    assert!(editor.errors.status(&StatusKey::RenderWarning).is_some());
    // The budget's 16 MiB, and the frame being drawn, which may stay over it: far under the hundred
    // MiB the 1.2 million particles sprayed would take.
    const MOST_IN_USE: u64 = 48 << 20;
    let in_use = editor.runtime().cache_bytes_in_use().vram;
    assert!(in_use < MOST_IN_USE, "{} MiB in use", in_use >> 20);
    while editor.take_error().is_some() {}
}

/// The Inspector of a placed particle scene says the minimum rate it
/// applies without building its scene's graph on a frame where nothing
/// changed.
#[test]
fn the_applied_minimum_rate_costs_no_projection_on_an_idle_frame() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let placed = place_particles_previewed(&mut editor, graph, particles);
    set_min_rate(&mut editor, placed, 30.0);
    editor
        .run_command(canvas::Select {
            nodes: BTreeSet::from([placed]),
            wires: BTreeSet::new(),
        })
        .unwrap();
    editor.settle();
    assert!(editor.ui().query_by_label_contains("Applied:").is_some());
    let built = editor.document().scenes_translated();
    for _ in 0..5 {
        editor.step();
    }
    assert_eq!(editor.document().scenes_translated(), built);
}

/// The particle scene `particles` placed in `graph`, previewed: answers the
/// placing UiNode.
fn place_particles_previewed(
    editor: &mut TestEditor,
    graph: SceneId,
    particles: SceneId,
) -> NodeId {
    editor.run_command(scene::Show { scene: graph }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(particles)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    super::render_node(editor, placed);
    placed
}

fn set_min_rate(editor: &mut TestEditor, placed: NodeId, rate_in_hertz: f64) {
    editor
        .run_command(graph::SetSlotValue {
            holder: placed.into(),
            slot: SlotId::new(MIN_RATE_INPUT).unwrap(),
            value: Some(Value::Frequency(FrequencyValue(rate_in_hertz))),
        })
        .unwrap();
}

/// Turns `fault.call_error` on: every call of a placed scene fails.
fn fail_every_call(editor: &mut TestEditor) {
    editor
        .run_command(debug_options::Set::switch("fault.call_error", true))
        .unwrap();
}

/// A render error crossing two calls - a particle scene placed in a graph
/// scene, placed in the graph shown - is located on the UiNode of the graph
/// shown, the outermost.
#[test]
fn a_render_error_crossing_a_nested_call_is_located_on_the_outer_node() {
    let mut editor = TestEditor::new();
    let shown = editor.shown_scene();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    editor.node(AddNode {
        placing: built_in("particles.sprites").into(),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let inner = editor.add_blank_graph_scene();
    let placed = place_particles_previewed(&mut editor, inner, particles);
    let output = editor.node(AddNode {
        placing: Placing::Intrinsic("output.image".to_owned()),
        place_at: PlaceAt::Free {
            scene: inner,
            top_left: Pos2::new(400.0, 0.0),
        },
        input: None,
    });
    editor
        .run_command(graph::Connect {
            from: OutPin {
                node: placed,
                output: output_id("image"),
            },
            to: output_ui_node_pin(output),
            quick_fix: None,
        })
        .unwrap();
    editor.run_command(scene::Show { scene: shown }).unwrap();
    let outer = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(inner)),
        place_at: PlaceAt::Free {
            scene: shown,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    super::render_node(&mut editor, outer);
    fail_every_call(&mut editor);
    for _ in 0..4 {
        editor.step();
    }
    let status = editor
        .errors
        .status(&StatusKey::Render)
        .expect("a render error");
    assert_eq!(status.nodes(), [outer]);
    while editor.take_error().is_some() {}
}

/// The particles of a particle scene being made: a Spray pool, its speed
/// one of the scene's inputs or not, or a population of a Table's rows.
#[derive(Debug, Clone, Copy)]
enum Particles {
    Spray,
    SprayOfAnInputSpeed,
    FromTable,
}

/// A particle scene drawing its particles, with its renderer or the default
/// one, placed in a graph scene, its image wired to the graph scene's output,
/// renders with no error: previewed as that scene's output or through a scene
/// placing it, and exported.
#[test]
fn a_particle_scene_wired_to_a_graph_output_renders() {
    let all = [
        Particles::Spray,
        Particles::SprayOfAnInputSpeed,
        Particles::FromTable,
    ];
    let cases = (all.into_iter()).flat_map(|particles_made| {
        [false, true].into_iter().flat_map(move |with_renderer| {
            [false, true].map(|from_outside| (particles_made, with_renderer, from_outside))
        })
    });
    for (particles_made, with_renderer, from_outside) in cases {
        let case = format!(
            "{particles_made:?}, with a renderer: {with_renderer}, previewed from outside: {from_outside}"
        );
        let mut editor = TestEditor::new();
        let shown = editor.shown_scene();
        let particles = add_particle_scene(&mut editor);
        match particles_made {
            Particles::Spray => {
                place_spray(&mut editor, particles);
            }
            Particles::SprayOfAnInputSpeed => {
                let spray = place_spray(&mut editor, particles);
                let speed = editor.node(AddNode {
                    placing: Placing::Intrinsic("input.number".to_owned()),
                    place_at: PlaceAt::Free {
                        scene: particles,
                        top_left: Pos2::ZERO,
                    },
                    input: None,
                });
                editor
                    .run_command(graph::Connect {
                        from: input_ui_node_pin(speed),
                        to: InPin {
                            node: spray,
                            input: input_id("speed"),
                        },
                        quick_fix: None,
                    })
                    .unwrap();
            }
            Particles::FromTable => table_into_a_population(&mut editor, particles),
        }
        if with_renderer {
            place_sprites(&mut editor, particles);
        }
        let graph = graph_scene_showing(&mut editor, particles);
        if from_outside {
            editor.run_command(scene::Show { scene: shown }).unwrap();
            let outer = editor.node(AddNode {
                placing: Placing::Scene(SceneToRun::Scene(graph)),
                place_at: PlaceAt::Free {
                    scene: shown,
                    top_left: Pos2::ZERO,
                },
                input: None,
            });
            super::render_node(&mut editor, outer);
        } else {
            super::render_output(&mut editor);
        }
        for _ in 0..4 {
            editor.step();
        }
        editor.settle();
        assert_eq!(export(&mut editor, 8, 6).dimensions(), (8, 6), "{case}");
        for key in [StatusKey::Render, StatusKey::Compile] {
            let status = editor
                .errors
                .status(&key)
                .map(|report| report.error.to_string());
            assert!(status.is_none(), "{case}: {status:?}");
        }
        assert!(editor.take_error().is_none(), "{case}");
    }
}

/// With no renderer placed, a particle scene draws its particles as sprites
/// at their defaults: its preview shows them, with no error. Placing a
/// renderer replaces that default, drawing once a frame as it did, never
/// twice; and read only for its particles' Table, the scene draws nothing of
/// its own, its image unread.
#[test]
fn a_particle_scene_with_no_renderer_draws_its_particles_as_sprites() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let particles = add_particle_scene(&mut editor);
    place_spray(&mut editor, particles);
    let implicit_draws = render_passes_over_frames(&mut editor);
    assert!(implicit_draws > 0);
    assert!(
        shows_a_particle(&mut editor),
        "the preview shows no particle"
    );

    // The Table alone, drawn by a renderer outside the scene.
    let graph = editor.add_blank_graph_scene();
    editor.run_command(scene::Show { scene: graph }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(particles)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let sprites = place_sprites(&mut editor, graph);
    let output = editor.node(AddNode {
        placing: Placing::Intrinsic("output.image".to_owned()),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::new(400.0, 0.0),
        },
        input: None,
    });
    for (from, from_output, to, to_input) in [
        (placed, "particles", sprites, "particles"),
        (sprites, "image", output, GRAPH_UI_NODE_PIN),
    ] {
        editor
            .run_command(graph::Connect {
                from: OutPin {
                    node: from,
                    output: output_id(from_output),
                },
                to: InPin {
                    node: to,
                    input: input_id(to_input),
                },
                quick_fix: None,
            })
            .unwrap();
    }
    super::render_output(&mut editor);
    assert_eq!(render_passes_over_frames(&mut editor), implicit_draws);

    editor
        .run_command(scene::Show { scene: particles })
        .unwrap();
    place_sprites(&mut editor, particles);
    super::render_output(&mut editor);
    assert_eq!(render_passes_over_frames(&mut editor), implicit_draws);
    for key in [StatusKey::Render, StatusKey::Compile] {
        let status = (editor.errors.status(&key)).map(|report| report.error.to_string());
        assert!(status.is_none(), "{status:?}");
    }
}

/// The renderer a particle scene draws with while it places none is held off its canvas, no
/// UiNode: placing one removes it in that command's undo entry, and deleting the scene removes it
/// with the scene, each undo bringing it back.
#[test]
fn the_renderer_a_particle_scene_draws_with_goes_with_the_scene() {
    let mut editor = TestEditor::new();
    editor.add_blank_graph_scene();
    let particles = add_particle_scene(&mut editor);
    let renderer = held_renderer(&editor, particles).unwrap();
    let graph = editor.document().scene_graph(particles).unwrap();
    assert!(graph.node(renderer).is_none());

    place_sprites(&mut editor, particles);
    editor.settle();
    assert_eq!(held_renderer(&editor, particles), None);
    super::undo(&mut editor);
    editor.settle();
    assert_eq!(held_renderer(&editor, particles), Some(renderer));

    editor
        .run_command(scene::Delete { scene: particles })
        .unwrap();
    editor.settle();
    assert!(editor.document().placement(renderer).is_none());
    super::undo(&mut editor);
    editor.settle();
    assert_eq!(held_renderer(&editor, particles), Some(renderer));
}

/// The renderer the particle scene `scene` holds off its canvas while it places none.
fn held_renderer(editor: &TestEditor, scene: SceneId) -> Option<NodeId> {
    let document = editor.document();
    (document.placements_in(scene).map(|(id, _)| id)).find(|id| {
        matches!(
            document.placement(*id).map(|view| view.at),
            Some(PlacementAt::Held {
                held_by: HeldBy::Renderer,
                ..
            })
        )
    })
}

/// The sprite renderer, placed in `scene`.
fn place_sprites(editor: &mut TestEditor, scene: SceneId) -> NodeId {
    editor.node(AddNode {
        placing: built_in("particles.sprites").into(),
        place_at: PlaceAt::Free {
            scene,
            top_left: Pos2::ZERO,
        },
        input: None,
    })
}

/// The render passes the preview's runtime ran over a few frames, once what
/// it shows has compiled.
fn render_passes_over_frames(editor: &mut TestEditor) -> u64 {
    let render_passes = |editor: &mut TestEditor| {
        let counters = editor.run_command_json(ReadCounters);
        counters["OpsExecuted"]["by_op_kind"]["Render Pass"]
            .as_u64()
            .unwrap_or(0)
    };
    editor.settle();
    let before = render_passes(editor);
    for _ in 0..4 {
        editor.step();
    }
    render_passes(editor) - before
}

/// A new graph scene, shown, placing `particles` with its image wired to
/// its output.
fn graph_scene_showing(editor: &mut TestEditor, particles: SceneId) -> SceneId {
    let graph = editor.add_blank_graph_scene();
    editor.run_command(scene::Show { scene: graph }).unwrap();
    let placed = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(particles)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let output = editor.node(AddNode {
        placing: Placing::Intrinsic("output.image".to_owned()),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::new(400.0, 0.0),
        },
        input: None,
    });
    editor
        .run_command(graph::Connect {
            from: OutPin {
                node: placed,
                output: output_id("image"),
            },
            to: output_ui_node_pin(output),
            quick_fix: None,
        })
        .unwrap();
    graph
}

/// A new table in `particles`, of one row whose column `at` plays the
/// particles' position, wired into "Particles from Table".
fn table_into_a_population(editor: &mut TestEditor, particles: SceneId) {
    let table_node = new_table_of_positions(editor, particles);
    let population = editor.node(AddNode {
        placing: Placing::Intrinsic("particles.from_table".to_owned()),
        place_at: PlaceAt::Free {
            scene: particles,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor
        .run_command(graph::Connect {
            from: OutPin {
                node: table_node,
                output: output_id("table"),
            },
            to: output_ui_node_pin(population),
            quick_fix: None,
        })
        .unwrap();
    editor.settle();
    // Nothing was wired into it before the wire.
    assert!(editor.take_error().is_some());
}

/// The UiNode of a new table in `particles`, of one row whose column `at`
/// plays the particles' position.
fn new_table_of_positions(editor: &mut TestEditor, particles: SceneId) -> NodeId {
    let CommandOutput::Json(answer) = editor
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
    editor
        .run_command(table::AddRow {
            table: Some(TableAt::Scene(table)),
            index: None,
            ..Default::default()
        })
        .unwrap();
    (editor.document().nodes())
        .find(|(_, node)| node.payload.node.scene() == Some(table))
        .map(|(id, _)| id)
        .unwrap()
}

/// A particle scene placed as a scene is an Image Generator, blue, its image
/// first; turned into a pack from the Inspector's command, it joins the
/// system holding it, in the particles' colour. A node graph holds no pack.
#[test]
fn a_particle_scene_switches_between_an_image_generator_and_a_pack() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let placed = add_particle_scene(&mut editor);
    place_spray(&mut editor, placed);
    let host = add_particle_scene(&mut editor);
    place_spray(&mut editor, host);
    let node = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(placed)),
        place_at: PlaceAt::Free {
            scene: host,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    let payload = |editor: &TestEditor| {
        editor
            .document()
            .node(node)
            .unwrap()
            .payload
            .derived()
            .clone()
    };
    let interface = payload(&editor).interface().cloned().unwrap();
    assert_eq!(interface.archetype(), Some(Archetype::Generator));
    assert!(
        interface.outputs[0]
            .contract
            .slot_type()
            .is_function_of_a_position_2d()
    );
    assert_eq!(
        Family::of_node(&editor.document().node(node).unwrap().payload),
        Family::Images
    );
    editor
        .run_command(graph::SetPlacedAs {
            node,
            placed_as: PlacedAs::Pack,
        })
        .unwrap();
    editor.settle();
    assert!(matches!(
        payload(&editor).particle_role(),
        ParticleRole::Pack(())
    ));
    assert_eq!(
        Family::of_node(&editor.document().node(node).unwrap().payload),
        Family::Particles
    );
    let in_the_graph = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(placed)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    let packed_there = editor.try_run_command(graph::SetPlacedAs {
        node: in_the_graph,
        placed_as: PlacedAs::Pack,
    });
    assert!(matches!(
        packed_there,
        Ok(CommandCompletion::Unavailable { .. })
    ));
}

/// A pack pasted where none may be, a node graph, runs its particle scene
/// on its own there.
#[test]
fn a_pack_pasted_in_a_node_graph_runs_on_its_own() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let packed = add_particle_scene(&mut editor);
    place_spray(&mut editor, packed);
    let host = add_particle_scene(&mut editor);
    let pack = editor.node(AddNode {
        placing: Placing::Pack(packed),
        place_at: PlaceAt::Free {
            scene: host,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    let text = editor.portable_text([pack].into());
    editor
        .run_command(graph::Paste {
            scene: graph,
            at: Pos2::ZERO,
            text,
        })
        .unwrap();
    let pasted = (editor.document().scene_graph(graph).unwrap().nodes())
        .find_map(|(_, node)| {
            node.payload
                .node
                .kind()
                .placement()
                .map(|placement| placement.placed.clone())
        })
        .unwrap();
    assert!(matches!(pasted, Placed::Scene(_, PlacedAs::Scene)));
}

/// Gives birth to particles moving by `offset`, a Displacement of the scene's dimension.
const PUSH: &str = r#"
```json5
{
    inputs: [{id: "offset", type: "Displacement", default: [0, 0, 3]}],
    outputs: [
        {role: "emit_count"},
        {role: "spawn", type: {returns: {role: "velocity"}}},
    ],
}
```

```wgsl
fn emit_count() -> u32 { return 1u; }
fn spawn() -> Vector { return offset(); }
```
"#;

/// A rule's input naming a ValueType without its dimension shows in its particle scene's: a 2D
/// value set on it keeps the z it holds, which a 3D scene it is pasted into reads, and a 2D scene
/// it is pasted back into leaves alone.
#[test]
fn a_rule_s_value_set_in_2d_keeps_its_z_in_3d() {
    let mut editor = TestEditor::new();
    reload_rule_file(&mut editor, "push.clbbrick", PUSH);
    let flat = add_particle_scene(&mut editor);
    let push = editor.node(AddNode {
        placing: entry_id("push.clbbrick").into(),
        place_at: PlaceAt::Free {
            scene: flat,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    editor.settle();
    let shown = serde_json::from_str::<Value>(r#"{"Displacement2D": [1, 2]}"#).unwrap();
    editor
        .run_command(graph::SetSlotValue {
            holder: push.into(),
            slot: SlotId::new("offset").unwrap(),
            value: Some(shown),
        })
        .unwrap();
    editor.settle();
    let (read, held) = read_and_held_offset(&editor, push);
    assert_eq!(read, [1.0, 2.0]);
    assert_eq!(held.float_components().unwrap(), [1.0, 2.0, 3.0]);

    editor
        .run_command(scene::Add {
            scene: NewScene::Particles {
                dimension: Dimension::Three,
            },
        })
        .unwrap();
    let deep = editor.shown_scene();
    let in_3d = paste_rule_holding(&mut editor, push, &held, deep);
    assert_eq!(read_and_held_offset(&editor, in_3d).0, [1.0, 2.0, 3.0]);
    // Its default renderer draws 2D particles only, which the 3D scene says.
    while editor.take_error().is_some() {}
    let back_in_2d = paste_rule_holding(&mut editor, push, &held, flat);
    let (read, held) = read_and_held_offset(&editor, back_in_2d);
    assert_eq!(read, [1.0, 2.0]);
    assert_eq!(held.float_components().unwrap(), [1.0, 2.0, 3.0]);
}

/// What the compile reads of the input `offset` of `node`, and the value set on it.
fn read_and_held_offset(editor: &TestEditor, node: NodeId) -> (Vec<f64>, Value) {
    let payload = &editor.document().node(node).unwrap().payload;
    let (read, misfit) = (payload
        .input_values()
        .unwired_value(&SlotPath::of_slot(SlotId::new("offset").unwrap())))
    .unwrap();
    assert!(misfit.is_none(), "{misfit:?}");
    let held = payload.node.slot_value(input_id("offset")).unwrap().clone();
    (read.float_components().unwrap().to_vec(), held)
}

/// Pastes into `scene` a UiNode of the kind of `node`, `offset` set to `held`: the one pasted.
fn paste_rule_holding(
    editor: &mut TestEditor,
    node: NodeId,
    held: &Value,
    scene: SceneId,
) -> NodeId {
    let kind = editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .node
        .kind()
        .to_stored();
    let nodes = PortableNodes {
        nodes: vec![PortableNode {
            id: "1:0".parse().unwrap(),
            kind,
            pos: Pos2::ZERO,
            slot_values: [(input_id("offset"), held.clone())].into(),
            split_pins: Default::default(),
            tables: Default::default(),
            enabled: true,
            filter: Default::default(),
            owner: None,
            values_set_by_owner: Default::default(),
            quality: Default::default(),
        }],
        ..PortableNodes::default()
    };
    let ids_in = |editor: &TestEditor| -> BTreeSet<NodeId> {
        (editor.document().scene_graph(scene).unwrap().nodes())
            .map(|(id, _)| id)
            .collect()
    };
    let before = ids_in(editor);
    editor
        .run_command(graph::Paste {
            scene,
            at: Pos2::ZERO,
            text: nodes.to_clipboard_text().unwrap(),
        })
        .unwrap();
    editor.settle();
    (ids_in(editor).into_iter())
        .find(|id| !before.contains(id))
        .unwrap()
}

/// Color over Life places its colour's default, a Color Ramp passed as a function of the age,
/// which owns nothing for its argument (report 2026-12-16-ecf183ba).
#[test]
fn color_over_life_places_its_ramp_in_a_particle_scene() {
    let mut editor = TestEditor::new();
    let shipped = load_shipped_particle_rules(&mut editor);
    let named = |name: &str| {
        (shipped.iter())
            .find(|(shipped_name, _)| shipped_name == name)
            .map(|(_, id)| id.clone())
            .unwrap()
    };
    let particles = add_particle_scene(&mut editor);
    for rule in ["Spray", "Vortex", "Color over Life"] {
        let placed = editor.try_run_command(AddNode {
            placing: named(rule).into(),
            place_at: PlaceAt::Free {
                scene: particles,
                top_left: Pos2::ZERO,
            },
            input: None,
        });
        editor.settle();
        assert!(matches!(placed, Ok(CommandCompletion::Done(_))), "{rule}: {placed:?}");
    }
}
