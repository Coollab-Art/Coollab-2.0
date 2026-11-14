use crate::command::commands::debug_options::Set;
use crate::command::commands::runtime::{ReadCounters, ReadResources};
use crate::command::{CommandCompletion, CommandOutput};
use crate::debug_options::GPU_RESOURCES;
use crate::test_harness::TestEditor;

fn json(completion: CommandCompletion) -> serde_json::Value {
    match completion {
        CommandCompletion::Done(CommandOutput::Json(json)) => json,
        _ => panic!("expected a JSON answer"),
    }
}

/// A frame samples what the GPU and the cache hold, which the window draws
/// and the command answers.
#[test]
fn a_frame_samples_the_resources_the_window_and_the_command_show() {
    let mut editor = TestEditor::new();
    editor
        .run_command(Set {
            id: GPU_RESOURCES.id.to_owned(),
            value: true,
        })
        .unwrap();
    editor.step();
    let sample = json(editor.run_command(ReadResources).unwrap());
    assert!(sample["gpu"]["textures"].is_u64(), "{sample}");
    assert!(sample["cache"]["entries"].is_u64(), "{sample}");
}

#[test]
fn the_counters_answer_every_counter_with_its_op_kinds() {
    let mut editor = TestEditor::new();
    editor.step();
    let counters = json(editor.run_command(ReadCounters).unwrap());
    assert!(counters["OpsExecuted"]["total"].is_u64(), "{counters}");
    assert!(
        counters["TextureCopies"]["by_op_kind"].is_object(),
        "{counters}"
    );
}
