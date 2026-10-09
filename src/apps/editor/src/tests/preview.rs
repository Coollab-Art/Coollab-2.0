use super::place;
use crate::test_harness::TestEditor;
use egui::Pos2;

/// The user can fix it, so it must not read as a bug of ours.
#[test]
fn a_shader_that_does_not_compile_is_the_users_error() {
    let mut editor = TestEditor::new();
    place(&mut editor, "broken.fs", Pos2::ZERO);

    let error = editor.take_error().expect("the preview shows the error");
    assert!(!error.is_internal);
}
