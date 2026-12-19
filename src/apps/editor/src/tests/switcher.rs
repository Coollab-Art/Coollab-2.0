//! Editing a Switcher scene through its commands: its clips, its layers and their values, each
//! undone, and what a project keeps of it.

use super::{
    forget_library_files, load_entries_after_opening, place, redo, reload_entries, reload_entry,
    render_node, replaced, undo,
};
use crate::command::commands::graph::{
    AddNode, Connect, PickImplementation, PickScene, SetSlotValue,
};
use crate::command::commands::scene::{Add, NewScene, Show};
use crate::command::commands::switcher::{
    AddColumn, AddLayer, FillCell, MoveClip, MoveColumn, MoveLayer, RemoveClip, RemoveColumn,
    RemoveLayer, RenameLayer,
};
use crate::command::commands::{Placing, SceneToRun};
use crate::command::{Command, CommandCompletion, Refusal};
use crate::document::test_support::{brick_entry, entry_id, input_ui_node_pin, isf_entry};
use crate::document::{
    Edit, GridCell, HolderId, NodeId, PlacementAt, SceneId, StoredKind, input_id, output_id,
    output_ui_node_pin,
};
use crate::placeable::{self, PlaceAt};
use crate::test_harness::TestEditor;
use coollab_formats::ui_graph::{Producer, owned_id};
use coollab_formats::{
    GraphTemplate, GridColumnId, LayerId, TRANSITION_DURATION_INPUT, blend_input,
    selection_input_id, selection_options, transition_input,
};
use coollab_scenes::{Group, LibraryEntry};
use egui::Pos2;
use egui_noodle::{InPin, OutPin};
use slots::prelude::{DurationValue, EnumValue, Value};
use slots::{Archetype, Side, SlotId, SlotPath};
use std::collections::BTreeMap;
use std::time::Duration;
use strum::IntoEnumIterator;
use utils::ErrorKind;

/// A new Switcher scene, and its one layer.
pub(super) fn add_switcher(editor: &mut TestEditor) -> (SceneId, LayerId) {
    let answer = editor.run_command_json(Add {
        scene: NewScene::Switcher,
    });
    let scene: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    editor.settle();
    let layers = editor.document().switcher(scene).unwrap().layers();
    let [layer] = layers.keys().copied().collect::<Vec<_>>()[..] else {
        panic!("a new Switcher has one layer");
    };
    (scene, layer)
}

/// The columns of the Switcher `scene`, left to right.
pub(super) fn columns(editor: &TestEditor, scene: SceneId) -> Vec<GridColumnId> {
    let switcher = editor.document().switcher(scene).unwrap();
    (switcher.settings().columns.iter())
        .map(|column| column.id)
        .collect()
}

/// Fills `cell` of the Switcher `scene` with a clip of the test library's `name`.
pub(super) fn fill(editor: &mut TestEditor, scene: SceneId, cell: GridCell, name: &str) -> NodeId {
    let answer = editor.run_command_json(FillCell {
        scene,
        cell,
        place: entry_id(name).into(),
    });
    editor.settle();
    serde_json::from_value(answer["clip"].clone()).unwrap()
}

fn is_unavailable(editor: &mut TestEditor, command: impl Command + 'static) -> bool {
    matches!(
        editor.try_run_boxed_command(Box::new(command)),
        Ok(CommandCompletion::Unavailable { .. })
    )
}

/// The cell holding the clip `clip`.
pub(super) fn cell_of(editor: &TestEditor, clip: NodeId) -> Option<GridCell> {
    let scene = editor.document().scene_of(clip)?;
    let switcher = editor.document().switcher(scene)?;
    Some(switcher.clips().get(&clip)?.cell)
}

/// A new Switcher has columns and a layer whose transition and blend are nested in it.
#[test]
fn a_new_switcher_has_a_layer_with_a_transition_and_a_blend() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let switcher = editor.document().switcher(scene).unwrap();
    assert!(!switcher.settings().columns.is_empty());
    let nested = &switcher.layers()[&layer].nested;
    assert!(nested.contains_key(&transition_input()) && nested.contains_key(&blend_input()));
    for held in nested.values() {
        let at = editor
            .document()
            .placement(NodeId::placing(held.placement.id));
        assert!(at.unwrap().derived().interface().is_some());
    }
}

/// The editor starts with an empty library, its files loaded on a task: a Switcher and its layers
/// are added at once, each layer's transition and blend nested in it once the library holds them,
/// off the undo history - undoing a layer then removes it with them, in one step - and the layer
/// crossfades through its transition.
#[test]
fn a_layer_gets_its_transition_and_blend_once_the_library_holds_them() {
    let mut editor = TestEditor::new();
    let defaults: Vec<LibraryEntry> = [Group::Transition, Group::Blend]
        .map(|group| {
            (editor.scene_library().find(&group.default_implementation()))
                .unwrap()
                .clone()
        })
        .into();
    forget_library_files(
        &mut editor,
        defaults.iter().map(|entry| entry.location().clone()),
    );
    let (scene, bottom) = add_switcher(&mut editor);
    let answer = editor.run_command_json(AddLayer { scene, name: None });
    let top: LayerId = serde_json::from_value(answer["layer"].clone()).unwrap();
    editor.settle();
    let nested = |editor: &TestEditor, layer: LayerId| -> Vec<SlotId> {
        let switcher = editor.document().switcher(scene).unwrap();
        let layer = switcher.layers().get(&layer);
        (layer.into_iter())
            .flat_map(|layer| layer.nested.keys().cloned())
            .collect()
    };
    assert!(nested(&editor, bottom).is_empty() && nested(&editor, top).is_empty());
    // Meanwhile the Switcher says its layers have no blend yet.
    assert_eq!(editor.take_error().unwrap().kind(), ErrorKind::User);

    load_entries_after_opening(&mut editor, defaults);
    editor.settle();
    for layer in [bottom, top] {
        assert_eq!(
            nested(&editor, layer),
            vec![blend_input(), transition_input()]
        );
    }
    undo(&mut editor);
    let switcher = editor.document().switcher(scene).unwrap();
    assert!(!switcher.layers().contains_key(&top));
    assert!(editor.document().owned_at(top, &blend_input()).is_none());
    assert_eq!(
        nested(&editor, bottom),
        vec![blend_input(), transition_input()]
    );

    let pixels = switching_in(&mut editor, scene, bottom, AN_HOUR);
    assert!(fade_in(&pixels), "{pixels:?}");
}

/// A cell holds only a scene: a node of a graph's own dropped on it is refused, saying why - what
/// the editor toasts.
#[test]
fn a_cell_refuses_a_node_of_a_graph_s_own_saying_why() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let cell = GridCell {
        layer,
        column: columns(&editor, scene)[0],
    };
    let fill = FillCell {
        scene,
        cell,
        place: Placing::Intrinsic("value.number".to_owned()),
    };
    assert!(matches!(
        editor.try_run_command(fill),
        Ok(CommandCompletion::Unavailable {
            refusal: Refusal::Blocked,
            ..
        })
    ));
    assert!(
        editor
            .document()
            .switcher(scene)
            .unwrap()
            .clips()
            .is_empty()
    );
}

/// A layer renamed to nothing keeps its name.
#[test]
fn a_layer_is_never_renamed_to_nothing() {
    let mut editor = TestEditor::new();
    let (_, layer) = add_switcher(&mut editor);
    let blank = RenameLayer {
        layer,
        name: " ".to_owned(),
    };
    assert!(is_unavailable(&mut editor, blank));
}

/// A clip filled, moved and removed, each undone and redone.
#[test]
fn a_clip_is_filled_moved_and_removed_each_undone() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = columns(&editor, scene);
    let first = GridCell {
        layer,
        column: columns[0],
    };
    let clip = fill(&mut editor, scene, first, "generator.fs");
    let view = editor.document().placement(clip).unwrap();
    assert_eq!(view.at, PlacementAt::InCell { scene, cell: first });
    // A filled cell takes no other clip.
    let again = FillCell {
        scene,
        cell: first,
        place: entry_id("generator.fs").into(),
    };
    assert!(is_unavailable(&mut editor, again));

    let second = GridCell {
        layer,
        column: columns[2],
    };
    editor.run_command(MoveClip { clip, to: second }).unwrap();
    assert_eq!(cell_of(&editor, clip), Some(second));
    undo(&mut editor);
    assert_eq!(cell_of(&editor, clip), Some(first));
    redo(&mut editor);
    assert_eq!(cell_of(&editor, clip), Some(second));

    editor.run_command(RemoveClip { clip }).unwrap();
    assert_eq!(cell_of(&editor, clip), None);
    undo(&mut editor);
    assert_eq!(cell_of(&editor, clip), Some(second));

    undo(&mut editor); // The move.
    undo(&mut editor); // The fill.
    assert_eq!(cell_of(&editor, clip), None);
}

/// A layer added, moved and removed, its clips with it, each undone.
#[test]
fn a_layer_is_added_moved_and_removed_each_undone() {
    let mut editor = TestEditor::new();
    let (scene, bottom) = add_switcher(&mut editor);
    let answer = editor.run_command_json(AddLayer { scene, name: None });
    let top: LayerId = serde_json::from_value(answer["layer"].clone()).unwrap();
    editor.settle();
    let stacked = |editor: &TestEditor| -> Vec<LayerId> {
        let switcher = editor.document().switcher(scene).unwrap();
        switcher
            .stacked_layers()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    };
    assert_eq!(stacked(&editor), vec![bottom, top]);

    editor.run_command(MoveLayer { layer: top, to: 0 }).unwrap();
    assert_eq!(stacked(&editor), vec![top, bottom]);
    undo(&mut editor);
    assert_eq!(stacked(&editor), vec![bottom, top]);

    let cell = GridCell {
        layer: top,
        column: columns(&editor, scene)[1],
    };
    let clip = fill(&mut editor, scene, cell, "generator.fs");
    editor.run_command(RemoveLayer { layer: top }).unwrap();
    assert_eq!(stacked(&editor), vec![bottom]);
    assert_eq!(cell_of(&editor, clip), None);
    undo(&mut editor);
    assert_eq!(stacked(&editor), vec![bottom, top]);
    assert_eq!(cell_of(&editor, clip), Some(cell));

    undo(&mut editor); // The fill.
    undo(&mut editor); // The layer.
    assert_eq!(stacked(&editor), vec![bottom]);
}

/// A column added on the right and removed, each undone; a clip stays in its column whatever
/// column goes before it.
#[test]
fn a_column_is_added_and_removed_each_undone() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let before = columns(&editor, scene);
    let cell = GridCell {
        layer,
        column: before[2],
    };
    let clip = fill(&mut editor, scene, cell, "generator.fs");

    let answer = editor.run_command_json(AddColumn { scene, name: None });
    let added: GridColumnId = serde_json::from_value(answer["column"].clone()).unwrap();
    editor.settle();
    assert_eq!(columns(&editor, scene), [&before[..], &[added]].concat());
    undo(&mut editor);
    assert_eq!(columns(&editor, scene), before);

    let first = before[0];
    editor
        .run_command(RemoveColumn {
            scene,
            column: first,
        })
        .unwrap();
    assert_eq!(columns(&editor, scene), before[1..]);
    assert_eq!(cell_of(&editor, clip), Some(cell));
    undo(&mut editor);
    assert_eq!(columns(&editor, scene), before);
}

/// The columns holding a clip stay.
#[test]
fn a_column_holding_a_clip_is_not_removed() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let column = columns(&editor, scene)[2];
    fill(
        &mut editor,
        scene,
        GridCell { layer, column },
        "generator.fs",
    );
    assert!(is_unavailable(&mut editor, RemoveColumn { scene, column }));
    assert!(columns(&editor, scene).contains(&column));
}

/// A column set on a layer's selection as any value is set: what its simulation reads.
#[test]
fn a_column_is_selected_through_the_layer_selection() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let columns = (editor.document().switcher(scene).unwrap().settings())
        .columns
        .clone();
    let second = Value::Enum(EnumValue::from_option(&selection_options(&columns)[2]));
    let node = HolderId::Layer(layer);
    editor
        .run_command(SetSlotValue {
            holder: node,
            slot: selection_input_id(),
            value: Some(second.clone()),
        })
        .unwrap();
    let selection = SlotPath::of_slot(selection_input_id());
    let values = editor.document().input_values(node).unwrap();
    let (read, _) = values.unwired_value(&selection).unwrap();
    assert_eq!(read.into_owned(), second);
    assert!(
        editor
            .document()
            .unwired_input_key(node, &selection_input_id())
            .is_some()
    );
}

/// A Switcher's clips and layers are there after a restart.
#[test]
fn a_switcher_is_there_after_a_restart() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let column = columns(&editor, scene)[1];
    fill(
        &mut editor,
        scene,
        GridCell { layer, column },
        "generator.fs",
    );
    let before = editor.document().to_switcher(scene).unwrap();

    let editor = editor.restart();
    assert_eq!(editor.document().to_switcher(scene).unwrap(), before);
}

/// A column moved, its clips with it, undone.
#[test]
fn a_column_is_moved_undone() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let before = columns(&editor, scene);
    let cell = GridCell {
        layer,
        column: before[0],
    };
    let clip = fill(&mut editor, scene, cell, "generator.fs");

    editor
        .run_command(MoveColumn {
            scene,
            column: before[0],
            to: 1,
        })
        .unwrap();
    let mut moved = before.clone();
    moved.swap(0, 1);
    assert_eq!(columns(&editor, scene), moved);
    assert_eq!(cell_of(&editor, clip), Some(cell));
    undo(&mut editor);
    assert_eq!(columns(&editor, scene), before);
    redo(&mut editor);
    assert_eq!(columns(&editor, scene), moved);
}

/// A layer's selection names its column by its id: removing a column on its left leaves it
/// selecting the same column.
#[test]
fn removing_a_column_left_of_the_selected_one_keeps_the_selection_on_its_column() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let before = (editor.document().switcher(scene).unwrap().settings())
        .columns
        .clone();
    let third = Value::Enum(EnumValue::from_option(&selection_options(&before)[3]));
    let node = HolderId::Layer(layer);
    let slot = selection_input_id();
    editor
        .run_command(SetSlotValue {
            holder: node,
            slot: slot.clone(),
            value: Some(third),
        })
        .unwrap();

    editor
        .run_command(RemoveColumn {
            scene,
            column: before[0].id,
        })
        .unwrap();
    let after = (editor.document().switcher(scene).unwrap().settings())
        .columns
        .clone();
    let values = editor.document().input_values(node).unwrap();
    let (read, misfit) = values.unwired_value(&SlotPath::of_slot(slot)).unwrap();
    assert!(misfit.is_none());
    let Value::Enum(selected) = read.into_owned() else {
        panic!("a layer's selection is an Enum");
    };
    let options = selection_options(&after);
    let index = selected.index_in(&options).unwrap();
    assert_eq!(options[index].as_string, before[2].id.to_string());
}

/// A scene picked for an input of a clip taking a function nests in it, as in a UiNode's.
#[test]
fn a_scene_is_picked_for_an_input_of_a_clip() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let cell = GridCell {
        layer,
        column: columns(&editor, scene)[0],
    };
    let clip = fill(&mut editor, scene, cell, "Bricks/Outline.clbbrick");
    // An Outline gives a shape, no image: the clip shows none, which is not what this tests.
    editor.take_error();
    editor
        .run_command(PickScene {
            node: clip,
            slot: "shape".to_owned(),
            scene: entry_id("Bricks/Square.clbbrick").into(),
        })
        .unwrap();
    editor.settle();
    let shape = SlotId::new("shape").unwrap();
    let nested = editor.document().owned_at(clip, &shape).unwrap();
    let placed = editor
        .document()
        .stored_kind(nested)
        .unwrap()
        .scene()
        .unwrap();
    assert_eq!(editor.document().scene(placed).unwrap().name(), "Square");
}

/// A transition lasting long enough that it barely moves over the frames [`switching_in`] renders.
const AN_HOUR: Duration = Duration::from_secs(3600);

/// The middle of the preview over the frames after the Switcher `scene`, shown in it, switches
/// its layer `layer` from nothing to a clip of a white generator filled into its first column,
/// through a transition lasting `transition`.
fn switching_in(
    editor: &mut TestEditor,
    scene: SceneId,
    layer: LayerId,
    transition: Duration,
) -> Vec<[u8; 4]> {
    let column = columns(editor, scene)[0];
    fill(editor, scene, GridCell { layer, column }, "generator.fs");
    editor.run_command(Show { scene }).unwrap();
    let duration = DurationValue::from_seconds_f64(transition.as_secs_f64());
    editor
        .run_command(SetSlotValue {
            holder: HolderId::Layer(layer),
            slot: SlotId::new(TRANSITION_DURATION_INPUT).unwrap(),
            value: Some(Value::Duration(duration)),
        })
        .unwrap();
    editor.settle();
    let columns = (editor.document().switcher(scene).unwrap().settings())
        .columns
        .clone();
    let first = Value::Enum(EnumValue::from_option(&selection_options(&columns)[1]));
    editor
        .run_command(SetSlotValue {
            holder: HolderId::Layer(layer),
            slot: selection_input_id(),
            value: Some(first),
        })
        .unwrap();
    editor.settle();
    (0..3)
        .map(|_| {
            editor.advance(Duration::from_millis(20));
            editor.render_preview_middle_pixel().unwrap().unwrap()
        })
        .collect()
}

/// Whether `pixels`, from [`switching_in`], are the start of a crossfade from nothing: still
/// transparent, where a cut shows the white clip at once.
fn fade_in(pixels: &[[u8; 4]]) -> bool {
    pixels.iter().all(|[.., alpha]| *alpha < 16)
}

/// Whether `pixels`, from [`switching_in`], show the white clip, switched to at once.
fn shown(pixels: &[[u8; 4]]) -> bool {
    pixels.iter().all(|[.., alpha]| *alpha > 240)
}

/// A layer crossfades through the transition it starts with.
#[test]
fn a_layer_crossfades_through_its_transition() {
    let mut editor = TestEditor::new();
    let (scene, layer) = add_switcher(&mut editor);
    let pixels = switching_in(&mut editor, scene, layer, AN_HOUR);
    assert!(fade_in(&pixels), "{pixels:?}");
}

/// How the nodes menu of a scene lists one of the project's scenes ([`listing_in`]).
#[derive(Debug, PartialEq)]
enum Listing {
    NotListed,
    Greyed,
    Placeable,
}

/// How the nodes menu of the scene `into` lists the project's scene `scene`.
fn listing_in(editor: &TestEditor, into: SceneId, scene: SceneId) -> Listing {
    let placing = Placing::Scene(SceneToRun::Scene(scene));
    let entries = placeable::entries(editor.document(), editor.scene_library(), into);
    match entries.into_iter().find(|entry| entry.placing == placing) {
        None => Listing::NotListed,
        Some(entry) if entry.placeable_here.is_ok() => Listing::Placeable,
        Some(_) => Listing::Greyed,
    }
}

/// A Switcher is placed in a node graph like any scene: its nodes menu lists it, and the UiNode
/// placing it shows the clip its layer shows.
#[test]
fn a_switcher_is_placed_in_a_graph_and_shows_its_clip() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let (switcher, layer) = add_switcher(&mut editor);
    switching_in(&mut editor, switcher, layer, Duration::ZERO);
    editor.run_command(Show { scene: graph }).unwrap();
    assert_eq!(listing_in(&editor, graph, switcher), Listing::Placeable);
    let node = editor.node(AddNode {
        placing: Placing::Scene(SceneToRun::Scene(switcher)),
        place_at: PlaceAt::Free {
            scene: graph,
            top_left: Pos2::ZERO,
        },
        input: None,
    });
    render_node(&mut editor, node);
    let pixels: Vec<[u8; 4]> = (0..3)
        .map(|_| {
            editor.advance(Duration::from_millis(20));
            editor.render_preview_middle_pixel().unwrap().unwrap()
        })
        .collect();
    assert!(shown(&pixels), "{pixels:?}");
}

/// A Switcher one of whose clips places a graph is listed in that graph's nodes menu, greyed: it
/// would place itself.
#[test]
fn a_switcher_placing_the_graph_holding_it_is_greyed() {
    let mut editor = TestEditor::new();
    let graph = editor.shown_scene();
    let (switcher, layer) = add_switcher(&mut editor);
    let cell = GridCell {
        layer,
        column: columns(&editor, switcher)[0],
    };
    editor
        .run_command(FillCell {
            scene: switcher,
            cell,
            place: Placing::Scene(SceneToRun::Scene(graph)),
        })
        .unwrap();
    editor.settle();
    // The graph's Output has nothing wired into it, which is not what this tests.
    editor.take_error();
    assert_eq!(listing_in(&editor, graph, switcher), Listing::Greyed);
}

/// A Switcher fills a cell of another, as any scene giving an image does.
#[test]
fn a_switcher_fills_a_cell_of_another() {
    let mut editor = TestEditor::new();
    let (inner, _) = add_switcher(&mut editor);
    let (outer, layer) = add_switcher(&mut editor);
    assert_eq!(listing_in(&editor, outer, inner), Listing::Placeable);
    let cell = GridCell {
        layer,
        column: columns(&editor, outer)[0],
    };
    editor
        .run_command(FillCell {
            scene: outer,
            cell,
            place: Placing::Scene(SceneToRun::Scene(inner)),
        })
        .unwrap();
    editor.settle();
    assert_eq!(cell_placing(&editor, outer, inner), Some(cell));
}

/// The cell of the Switcher `switcher` holding a clip placing `placed`.
fn cell_placing(editor: &TestEditor, switcher: SceneId, placed: SceneId) -> Option<GridCell> {
    let switcher = editor.document().switcher(switcher)?;
    (switcher.clips().values())
        .find(|clip| clip.placement.placed.scene() == Some(placed))
        .map(|clip| clip.cell)
}

/// A new graph scene of `template`, shown, each of its parts wired through a UiNode placing the
/// test library's `brick`, which plays the same parts.
fn graph_scene_through(editor: &mut TestEditor, template: GraphTemplate, brick: &str) -> SceneId {
    let answer = editor.run_command_json(Add {
        scene: NewScene::Graph { template },
    });
    let scene: SceneId = serde_json::from_value(answer["scene"].clone()).unwrap();
    editor.settle();
    let placed = place(editor, brick, Pos2::ZERO);
    let document = editor.document();
    let interface = document.entry_interface(placed).unwrap();
    let mut wires = Vec::new();
    for (id, node) in document.scene_graph(scene).unwrap().nodes() {
        let Some(part) = node.payload.node.kind().archetype_part() else {
            continue;
        };
        match part.side() {
            Side::Input => {
                let input = interface.input_playing(part).unwrap();
                let into = InPin {
                    node: placed,
                    input: input_id(input.contract.id.as_str()),
                };
                wires.push((input_ui_node_pin(id), into));
            }
            Side::Output => {
                let output = interface.output_playing(part).unwrap();
                let out_of = OutPin {
                    node: placed,
                    output: output_id(output.contract.id.as_str()),
                };
                wires.push((out_of, output_ui_node_pin(id)));
            }
        }
    }
    for (from, to) in wires {
        let connect = Connect {
            from,
            to,
            quick_fix: None,
        };
        editor.run_command(connect).unwrap();
    }
    editor.settle();
    scene
}

/// Picks `scene` for the transition or the blend of `layer`, under `input`.
fn pick_for_layer(editor: &mut TestEditor, layer: LayerId, input: &SlotId, scene: SceneToRun) {
    let nested = editor.document().owned_at(layer, input).unwrap();
    editor
        .run_command(PickImplementation {
            node: nested,
            scene,
        })
        .unwrap();
    editor.settle();
}

/// A transition or a blend scene made from its template and picked for a layer applies, its
/// output read by the part it plays: a transition crossfades rather than cutting, a blend shows
/// the clip over nothing rather than failing the Switcher. Each layer read `main`, Mix Colors'
/// and Over's output, from any scene picked after them.
#[test]
fn every_transition_and_blend_template_picked_for_a_layer_applies() {
    for template in GraphTemplate::iter() {
        let (brick, input) = match template.archetype() {
            Archetype::Transition => ("Bricks/Mix Colors.clbbrick", transition_input()),
            Archetype::Blend => ("Bricks/Screen.clbbrick", blend_input()),
            Archetype::Generator | Archetype::Modifier | Archetype::Sink => continue,
        };
        let mut editor = TestEditor::new();
        let (switcher, layer) = add_switcher(&mut editor);
        let picked = graph_scene_through(&mut editor, template, brick);
        pick_for_layer(&mut editor, layer, &input, SceneToRun::Scene(picked));
        if template.archetype() == Archetype::Transition {
            let pixels = switching_in(&mut editor, switcher, layer, AN_HOUR);
            assert!(fade_in(&pixels), "{template:?}: {pixels:?}");
        } else {
            let pixels = switching_in(&mut editor, switcher, layer, Duration::ZERO);
            assert!(shown(&pixels), "{template:?}: {pixels:?}");
        }
    }
}

/// A transition the user writes as an ISF, its output `image`, picked for a layer crossfades.
#[test]
fn a_layer_crossfades_through_an_isf_transition_picked_for_it() {
    const FADE: &str = r#"/*
{
  "DESCRIPTION": "a fade",
  "CATEGORIES": [],
  "INPUTS": [
    { "NAME": "startImage", "TYPE": "image" },
    { "NAME": "endImage", "TYPE": "image" },
    { "NAME": "progress", "TYPE": "float", "DEFAULT": 0.0 }
  ]
}
*/
void main() {
    gl_FragColor = mix(IMG_THIS_PIXEL(startImage), IMG_THIS_PIXEL(endImage), progress);
}
"#;
    let mut editor = TestEditor::new();
    reload_entry(&mut editor, isf_entry("fade.fs", FADE));
    let (scene, layer) = add_switcher(&mut editor);
    let fade = SceneToRun::Library(entry_id("fade.fs"));
    pick_for_layer(&mut editor, layer, &transition_input(), fade);
    let pixels = switching_in(&mut editor, scene, layer, AN_HOUR);
    assert!(fade_in(&pixels), "{pixels:?}");
}

/// Mix Colors, as the library file `path`, its output `output`.
fn fade_brick(path: &str, output: &str) -> LibraryEntry {
    let text = include_str!("../../res/Library/Images/Mix Colors.clbbrick");
    let text = replaced(text, "{id: \"main\"", &format!("{{id: \"{output}\""));
    brick_entry(
        path,
        &replaced(&text, "fn main()", &format!("fn {output}()")),
    )
}

/// A new version of a layer's transition renaming its output still crossfades: no output id
/// stored to go stale.
#[test]
fn a_layer_s_transition_whose_new_version_renames_its_output_still_crossfades() {
    let mut editor = TestEditor::new();
    reload_entries(
        &mut editor,
        vec![fade_brick("Bricks/Fade.clbbrick", "main")],
    );
    let (scene, layer) = add_switcher(&mut editor);
    let fade = SceneToRun::Library(entry_id("Bricks/Fade.clbbrick"));
    pick_for_layer(&mut editor, layer, &transition_input(), fade);
    reload_entries(
        &mut editor,
        vec![fade_brick("Bricks/Fade.clbbrick", "faded")],
    );
    editor.settle();
    let transition = editor
        .document()
        .owned_at(layer, &transition_input())
        .unwrap();
    assert_eq!(
        editor.document().nested_output(transition).unwrap(),
        output_id("faded")
    );
    let pixels = switching_in(&mut editor, scene, layer, AN_HOUR);
    assert!(fade_in(&pixels), "{pixels:?}");
}

/// A project of format 15 stores on each placement nested in an input the output first placed
/// there: a layer's transition picked since, a graph scene whose output is no `main`, still
/// stores Mix Colors' `main`. Read as it is, that stale output no longer counts: it crossfades.
#[test]
fn a_transition_storing_a_stale_output_still_crossfades() {
    let mut editor = TestEditor::new();
    let (switcher, layer) = add_switcher(&mut editor);
    let picked = graph_scene_through(
        &mut editor,
        GraphTemplate::ImageTransition,
        "Bricks/Mix Colors.clbbrick",
    );
    let input = transition_input();
    let mix_colors = editor.document().owned_at(layer, &input).unwrap();
    let id = NodeId::placing(owned_id(Producer::Layer(layer), &input, picked));
    editor
        .apply_unrecorded(vec![
            Edit::RemoveNode(mix_colors),
            Edit::AddOwned {
                id,
                owner: layer.into(),
                input: input.clone(),
                chosen_output: Some(output_id("main")),
                kind: StoredKind::placing_scene(picked),
                values_set_by_owner: BTreeMap::new(),
            },
        ])
        .unwrap();
    editor.settle();
    let at = editor.document().nested_at(id).unwrap();
    assert_eq!(at.chosen_output, Some(output_id("main")));
    let pixels = switching_in(&mut editor, switcher, layer, AN_HOUR);
    assert!(fade_in(&pixels), "{pixels:?}");
}
