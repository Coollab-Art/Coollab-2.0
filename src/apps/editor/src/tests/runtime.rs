use crate::command::CommandCompletion;
use crate::command::commands::debug_options::Set;
use crate::command::commands::gpu::CaptureFrames;
use crate::command::commands::runtime::{ReadCounters, ReadResources};
use crate::debug_options::RUNTIME_RESOURCES;
use crate::test_harness::TestEditor;
use utils::DebugOptionValue;

/// A frame samples what the GPU and the cache hold, which the command answers
/// with the window open.
#[test]
fn a_frame_samples_the_resources_the_command_answers_with_the_window_open() {
    let mut editor = TestEditor::new();
    editor
        .run_command(Set {
            id: RUNTIME_RESOURCES.id.to_owned(),
            value: DebugOptionValue::Switch(true),
        })
        .unwrap();
    editor.step();
    let sample = editor.run_command_json(ReadResources);
    assert!(sample["held"]["gpu"]["textures"].is_u64(), "{sample}");
    assert!(sample["held"]["cache"]["entries"].is_u64(), "{sample}");
}

#[test]
fn the_counters_answer_every_counter_with_its_op_kinds() {
    let mut editor = TestEditor::new();
    editor.step();
    let counters = editor.run_command_json(ReadCounters);
    assert!(counters["OpsExecuted"]["total"].is_u64(), "{counters}");
    assert!(
        counters["TextureCopies"]["by_op_kind"].is_object(),
        "{counters}"
    );
}

/// Without RenderDoc or Xcode attached, the command is unavailable, and says
/// how to launch one.
#[test]
fn capturing_frames_needs_a_graphics_debugger() {
    let mut editor = TestEditor::new();
    let completion = editor
        .try_run_command(CaptureFrames {
            frames_from_now: 0,
            count: std::num::NonZeroU32::MIN,
        })
        .unwrap();
    assert!(matches!(completion, CommandCompletion::Unavailable { .. }));
}
