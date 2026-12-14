//! The Audio Levels UiNode: its bands added, removed, renamed and moved through their commands,
//! its pins following them, the wires and values of a band staying on it.

use super::{add_intrinsic, undo, wires};
use crate::command::commands::audio_levels::{AddBand, MoveBand, RemoveBand, RenameBand};
use crate::command::commands::graph::{Connect, Duplicate, SetSlotValue};
use crate::command::{CommandCompletion, CommandOutput};
use crate::document::{NodeId, UiNodeKind, output_id, output_ui_node_pin};
use crate::test_harness::TestEditor;
use coollab_formats::BandId;
use egui::Pos2;
use egui_noodle::{OutPin, Wire};
use slots::SlotId;
use slots::prelude::{FrequencyValue, Value};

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
            node: levels,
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
    let UiNodeKind::AudioLevels(bands) = editor.document().node(node).unwrap().payload.kind()
    else {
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
        .output_pins()
        .iter())
    .map(|pin| pin.path.to_string())
    .collect()
}
