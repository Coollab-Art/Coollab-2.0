//! The Audio Levels UiNode: its bands added, removed, renamed and moved through their commands,
//! its pins following them, the wires, values and mappings of a band staying on it; and its band
//! editor in the Inspector, over the spectrum its widget render draws: a band dragged, resized,
//! added with a double click and removed.

use super::{add_intrinsic, double_click_at, undo, wires};
use crate::command::commands::audio_levels::{AddBand, MoveBand, RemoveBand, RenameBand};
use crate::command::commands::canvas::Select;
use crate::command::commands::graph::{Connect, Duplicate, SetSlotValue};
use crate::command::commands::{controllers, virtual_controller};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::{MappingId, NodeId, ValueAddress, input_id, output_id, output_ui_node_pin};
use crate::inspector::{ADD_BAND_LABEL, REMOVE_BAND_LABEL, SPECTRUM_LABEL};
use crate::test_harness::TestEditor;
use control::{ControlKind, Takeover, VirtualController};
use coollab_formats::{
    AudioBands, BandId, InlineScene, spectrum_frequency_in_hertz, spectrum_position,
};
use egui::{Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_noodle::{OutPin, Wire, testing};
use slots::SlotId;
use slots::prelude::{FrequencyValue, NumberValue, Value, band_span_in_hertz};
use std::collections::BTreeSet;

const BASS: BandId = BandId::from_raw(1);

/// A band renamed and moved keeps its pins' ids, so the wire out of it stays on it; one added
/// gets pins of its own; and each is undone.
#[test]
fn a_band_renamed_and_moved_keeps_its_wire_and_each_edit_is_undone() {
    let mut editor = TestEditor::new();
    let (levels, wire) = levels_wired_out(&mut editor);
    let default = band_names(&editor, levels);

    editor
        .run_command(RenameBand {
            node: levels,
            band: BASS,
            name: "Low end".to_owned(),
        })
        .unwrap();
    editor
        .run_command(MoveBand {
            node: levels,
            band: BASS,
            index: 3,
        })
        .unwrap();
    let output = editor
        .run_command(AddBand {
            node: levels,
            name: Some("Kick".to_owned()),
            center_in_hertz: None,
            band: None,
        })
        .unwrap();
    editor.settle();
    let kick = added_band(output);
    assert_eq!(
        band_names(&editor, levels),
        ["Volume", "Mids", "Highs", "Low end", "Kick"]
    );
    assert_eq!(
        output_pins(&editor, levels),
        [0, 2, 3, 1]
            .map(|raw| output_pin(BandId::from_raw(raw)))
            .into_iter()
            .chain([output_pin(kick)])
            .collect::<Vec<_>>()
    );
    assert!(wires(&editor).contains(&wire));

    for _ in 0..3 {
        undo(&mut editor);
    }
    assert_eq!(band_names(&editor, levels), default);
    assert!(wires(&editor).contains(&wire));
}

/// Two bands added draw ids of their own.
#[test]
fn two_bands_added_draw_ids_of_their_own() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let levels = add_intrinsic(&mut editor, scene, "audio.levels", Pos2::ZERO);
    let mut add = || {
        added_band(
            editor
                .run_command(AddBand {
                    node: levels,
                    name: None,
                    center_in_hertz: None,
                    band: None,
                })
                .unwrap(),
        )
    };
    let (first, second) = (add(), add());
    assert_ne!(first, second);
}

/// A band removed takes its pins along; its last band stays.
#[test]
fn a_band_removed_takes_its_pins_along_but_the_last_stays() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let levels = add_intrinsic(&mut editor, scene, "audio.levels", Pos2::ZERO);
    for band in [0, 1, 2] {
        editor
            .run_command(RemoveBand {
                node: levels,
                band: BandId::from_raw(band),
            })
            .unwrap();
    }
    editor.settle();
    assert_eq!(
        output_pins(&editor, levels),
        [output_pin(BandId::from_raw(3))]
    );
    let last = editor.try_run_command(RemoveBand {
        node: levels,
        band: BandId::from_raw(3),
    });
    assert!(matches!(last, Ok(CommandCompletion::Unavailable { .. })));
    assert_eq!(
        output_pins(&editor, levels),
        [output_pin(BandId::from_raw(3))]
    );
}

/// A band's center is a value of its input: setting it recompiles nothing.
#[test]
fn setting_a_band_s_center_recompiles_nothing() {
    let mut editor = TestEditor::new();
    let (levels, _) = levels_wired_out(&mut editor);
    editor.settle();
    let compiles = editor.compiles_ended();
    assert!(compiles > 0);

    editor
        .run_command(SetSlotValue {
            holder: levels.into(),
            slot: SlotId::new(format!("{}_center", output_pin(BASS))).unwrap(),
            value: Some(Value::Frequency(FrequencyValue(80.0))),
        })
        .unwrap();
    editor.settle();
    assert_eq!(editor.compiles_ended(), compiles);
    assert_eq!(
        editor.slot_value_read(levels, &format!("{}_center", output_pin(BASS))),
        Some(Value::Frequency(FrequencyValue(80.0)))
    );
}

/// Two Audio Levels UiNodes hold bands of their own: editing one leaves the other's.
#[test]
fn two_audio_levels_are_edited_apart() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let first = add_intrinsic(&mut editor, scene, "audio.levels", Pos2::ZERO);
    let second = add_intrinsic(&mut editor, scene, "audio.levels", Pos2::new(0.0, 300.0));
    editor
        .run_command(AddBand {
            node: first,
            name: None,
            center_in_hertz: None,
            band: None,
        })
        .unwrap();
    editor
        .run_command(RenameBand {
            node: second,
            band: BASS,
            name: "Sub".to_owned(),
        })
        .unwrap();
    assert_eq!(
        band_names(&editor, first),
        ["Volume", "Bass", "Mids", "Highs", "Band 5"]
    );
    assert_eq!(
        band_names(&editor, second),
        ["Volume", "Sub", "Mids", "Highs"]
    );
}

/// A duplicate holds a copy of its original's bands, which it edits alone.
#[test]
fn a_duplicate_holds_its_own_copy_of_the_bands() {
    let mut editor = TestEditor::new();
    let scene = editor.shown_scene();
    let original = add_intrinsic(&mut editor, scene, "audio.levels", Pos2::ZERO);
    editor
        .run_command(RenameBand {
            node: original,
            band: BASS,
            name: "Sub".to_owned(),
        })
        .unwrap();
    let before = super::nodes(&editor);
    editor
        .run_command(Duplicate {
            nodes: Some([original].into()),
        })
        .unwrap();
    let copy = *super::nodes(&editor).difference(&before).next().unwrap();
    assert_eq!(band_names(&editor, copy), band_names(&editor, original));

    editor
        .run_command(RenameBand {
            node: copy,
            band: BASS,
            name: "Kick".to_owned(),
        })
        .unwrap();
    assert_eq!(
        band_names(&editor, original),
        ["Volume", "Sub", "Mids", "Highs"]
    );
}

/// A slider mapped onto a band's center still drives it once the band is moved and renamed: the
/// mapping names the band's input by its id, which neither changes.
#[test]
fn a_mapping_stays_on_its_band_through_a_move_and_a_rename() {
    let mut editor = TestEditor::new();
    let (levels, _) = levels_wired_out(&mut editor);
    let center = center_slot(BASS);
    let mapping = map_slider(&mut editor, levels, &center);
    editor
        .run_command(MoveBand {
            node: levels,
            band: BASS,
            index: 3,
        })
        .unwrap();
    editor
        .run_command(RenameBand {
            node: levels,
            band: BASS,
            name: "Low end".to_owned(),
        })
        .unwrap();
    editor.settle();

    for position in [0.0, 1.0] {
        editor
            .run_command(virtual_controller::MoveSlider {
                slider: 0,
                position,
            })
            .unwrap();
        editor.settle();
    }
    assert_ne!(number_set(&editor, levels, &center), default_bass_center());
    let target = &editor
        .document()
        .controller_mapping(mapping)
        .unwrap()
        .target;
    assert_eq!(
        *target,
        ValueAddress::Input {
            holder: levels.into(),
            slot: SlotId::new(&center).unwrap()
        }
    );
    assert!(editor.take_error().is_none());
}

/// The Inspector of an Audio Levels UiNode draws the spectrum it hears: its widget render
/// compiles, though nothing is wired out of it.
#[test]
fn the_spectrum_of_an_audio_levels_compiles_in_its_inspector() {
    let mut editor = TestEditor::new();
    selected_levels(&mut editor);
    let failures = editor.widget_render_failures();
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(editor.widget_renders_shown(), 1);
    assert!(editor.take_error().is_none());
}

/// A band's body dragged moves its center along the spectrum's axis, recompiling nothing, the
/// drag one undo entry; its edge dragged moves that edge only.
#[test]
fn a_band_dragged_moves_and_its_edge_resizes_it() {
    let mut editor = TestEditor::new();
    let levels = selected_levels(&mut editor);
    let compiles = editor.compiles_ended();
    let shift = 0.2;
    let body = on_band(&editor, 1, spectrum_position(default_bass_center()));
    drag(&mut editor, body, shift);
    let moved = spectrum_frequency_in_hertz(spectrum_position(default_bass_center()) + shift);
    let center = number_set(&editor, levels, &center_slot(BASS));
    assert!(
        (spectrum_position(center) - spectrum_position(moved)).abs() < 0.01,
        "{center} Hz, not about {moved} Hz"
    );
    assert_eq!(editor.compiles_ended(), compiles);
    undo(&mut editor);
    assert_eq!(
        number_set(&editor, levels, &center_slot(BASS)),
        default_bass_center()
    );

    // Bass spans 20 Hz to 250 Hz: its high edge dragged to 500 Hz, it spans 20 Hz to 500 Hz, its
    // low edge where it was.
    let edge = on_band(&editor, 1, spectrum_position(250.0));
    drag(
        &mut editor,
        edge,
        spectrum_position(500.0) - spectrum_position(250.0),
    );
    let width = number_set(&editor, levels, &width_slot(BASS));
    let center = number_set(&editor, levels, &center_slot(BASS));
    let (low, high) = band_span_in_hertz(center, width);
    assert!((low - 20.0).abs() < 0.5, "its low edge moved to {low} Hz");
    assert!((high - 500.0).abs() < 25.0, "its high edge is at {high} Hz");
    assert_eq!(editor.compiles_ended(), compiles);
    assert!(editor.take_error().is_none());
    // The drag set both its center and its width: one undo entry puts both back.
    undo(&mut editor);
    assert_eq!(
        number_set(&editor, levels, &center_slot(BASS)),
        default_bass_center()
    );
    assert!(editor.take_error().is_none());
}

/// A double click on a lane where its band is not adds a band there, selected: "-" then removes
/// it.
#[test]
fn a_double_click_adds_a_band_there_which_is_selected() {
    let mut editor = TestEditor::new();
    let levels = selected_levels(&mut editor);
    let at = on_band(&editor, 1, 0.8);
    double_click_at(&mut editor, at);
    let added = bands_of(&editor, levels);
    assert_eq!(added.len(), 5);
    let center = number_set(&editor, levels, &center_slot(added[4]));
    assert!(
        (spectrum_position(center) - 0.8).abs() < 0.01,
        "added at {center} Hz"
    );

    editor.ui().get_by_label(REMOVE_BAND_LABEL).click();
    editor.settle();
    assert_eq!(bands_of(&editor, levels), default_bands());
    assert!(editor.take_error().is_none());
}

/// "-" removes the band selected, then selects the one that took its place, else the one before:
/// pressed again and again, it removes all but one, and is then disabled. "+" adds a band.
#[test]
fn minus_removes_the_selected_band_then_its_neighbour_until_one_is_left() {
    let mut editor = TestEditor::new();
    let levels = selected_levels(&mut editor);
    let mids = on_band(&editor, 2, spectrum_position(1000.0));
    super::click_at(&mut editor, mids, PointerButton::Primary);
    for left in [[0, 1, 3].as_slice(), &[0, 1], &[0]] {
        editor.ui().get_by_label(REMOVE_BAND_LABEL).click();
        editor.settle();
        assert_eq!(
            bands_of(&editor, levels),
            left.iter()
                .copied()
                .map(BandId::from_raw)
                .collect::<Vec<_>>()
        );
    }
    let remove = editor.ui().get_by_label(REMOVE_BAND_LABEL);
    assert!(remove.accesskit_node().is_disabled());

    editor.ui().get_by_label(ADD_BAND_LABEL).click();
    editor.settle();
    assert_eq!(bands_of(&editor, levels).len(), 2);
    assert!(editor.take_error().is_none());
}

/// An Audio Levels UiNode in a blank graph scene, its Bass wired into a Number Output, which the
/// preview shows; and the wire.
fn levels_wired_out(editor: &mut TestEditor) -> (NodeId, Wire<NodeId>) {
    editor.add_blank_graph_scene();
    let scene = editor.shown_scene();
    let levels = add_intrinsic(editor, scene, "audio.levels", Pos2::ZERO);
    let output = add_intrinsic(editor, scene, "output.number", Pos2::new(400.0, 0.0));
    let wire = Wire {
        from: OutPin {
            node: levels,
            output: output_id(&output_pin(BASS)),
        },
        to: output_ui_node_pin(output),
    };
    editor
        .run_command(Connect {
            from: wire.from,
            to: wire.to,
            quick_fix: None,
        })
        .unwrap();
    (levels, wire)
}

/// The id of the band that adding one answered.
fn added_band(output: CommandOutput) -> BandId {
    let CommandOutput::Json(added) = output else {
        panic!("adding a band answers its id, not {output:?}");
    };
    added["band"].as_str().unwrap().parse().unwrap()
}

/// The id of the output pin of the band `band`.
fn output_pin(band: BandId) -> String {
    format!("band_{band}")
}

fn band_names(editor: &TestEditor, node: NodeId) -> Vec<String> {
    let payload = &editor.document().node(node).unwrap().payload;
    let Some(InlineScene::AudioLevels(bands)) = payload.node.kind().inline() else {
        panic!("node {node} is no Audio Levels node");
    };
    (bands.bands().iter())
        .map(|band| band.name.clone())
        .collect()
}

fn output_pins(editor: &TestEditor, node: NodeId) -> Vec<String> {
    (editor
        .document()
        .node(node)
        .unwrap()
        .payload
        .derived()
        .output_pins()
        .iter())
    .map(|pin| pin.path.to_string())
    .collect()
}

/// The center the Bass band starts at.
fn default_bass_center() -> f64 {
    AudioBands::default().band(BASS).unwrap().center_in_hertz.0
}

/// The ids of the bands an Audio Levels starts with: Volume, Bass, Mids, Highs.
fn default_bands() -> Vec<BandId> {
    (AudioBands::default().bands().iter())
        .map(|band| band.id)
        .collect()
}

/// An Audio Levels UiNode, placed and selected: its band editor shown in the Inspector.
fn selected_levels(editor: &mut TestEditor) -> NodeId {
    let scene = editor.shown_scene();
    let levels = add_intrinsic(editor, scene, "audio.levels", Pos2::ZERO);
    editor
        .run_command(Select {
            nodes: BTreeSet::from([levels]),
            wires: Default::default(),
        })
        .unwrap();
    editor.settle();
    levels
}

/// A point in the lane of the band at `index`, at `position` along the spectrum's axis.
fn on_band(editor: &TestEditor, index: usize, position: f64) -> Pos2 {
    let rect: Rect = editor.ui().get_by_label(SPECTRUM_LABEL).rect();
    let lane_height = rect.height() / default_bands().len() as f32;
    Pos2::new(
        rect.left() + position as f32 * rect.width(),
        rect.top() + lane_height * (index as f32 + 0.5),
    )
}

/// Drags from `from` by `by` of the spectrum's width, a frame per move.
fn drag(editor: &mut TestEditor, from: Pos2, by: f64) {
    let width = editor.ui().get_by_label(SPECTRUM_LABEL).rect().width();
    let to = from + egui::vec2(by as f32 * width, 0.0);
    for event in testing::drag(from, to, PointerButton::Primary, Modifiers::NONE) {
        editor.ui().event(event);
        editor.step();
    }
    editor.settle();
}

fn center_slot(band: BandId) -> String {
    format!("{}_center", output_pin(band))
}

fn width_slot(band: BandId) -> String {
    format!("{}_width", output_pin(band))
}

/// The number the input `slot` of `node` takes: the value set on it, else its default.
fn number_set(editor: &TestEditor, node: NodeId, slot: &str) -> f64 {
    let payload = &editor.document().node(node).unwrap().payload;
    let input = payload.derived().scene_input(input_id(slot)).unwrap();
    let (value, _) = payload.input_values().slot_value_or_default(input).unwrap();
    match value.as_ref() {
        Value::Frequency(FrequencyValue(number)) | Value::Number(NumberValue(number)) => *number,
        other => panic!("{slot} takes no number but {other:?}"),
    }
}

fn bands_of(editor: &TestEditor, node: NodeId) -> Vec<BandId> {
    let payload = &editor.document().node(node).unwrap().payload;
    let Some(InlineScene::AudioLevels(bands)) = payload.node.kind().inline() else {
        panic!("node {node} is no Audio Levels node");
    };
    bands.bands().iter().map(|band| band.id).collect()
}

/// Maps the virtual controller's slider 0 onto the input `slot` of `node`, its position winning
/// at once.
fn map_slider(editor: &mut TestEditor, node: NodeId, slot: &str) -> MappingId {
    let answer = editor.run_command_json(controllers::Map {
        target: ValueAddress::Input {
            holder: node.into(),
            slot: SlotId::new(slot).unwrap(),
        },
        control: VirtualController::control(ControlKind::Slider(0)),
        action: None,
    });
    let mapping = serde_json::from_value(answer["mapping"].clone()).unwrap();
    editor
        .run_command(controllers::SetTakeover {
            mapping,
            takeover: Takeover::Jump,
        })
        .unwrap();
    mapping
}
