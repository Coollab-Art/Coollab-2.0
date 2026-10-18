use super::place;
use crate::command::commands;
use crate::command::{CommandCompletion, CommandOutput};
use crate::test_harness::TestEditor;
use egui::Pos2;
use image::GenericImageView;

/// The user can fix it, so it must not read as a bug of ours.
#[test]
fn a_shader_that_does_not_compile_is_the_users_error() {
    let mut editor = TestEditor::new();
    place(&mut editor, "broken.fs", Pos2::ZERO);

    let error = editor.take_error().expect("the preview shows the error");
    assert_ne!(error.kind(), utils::ErrorKind::Internal);
}

/// The PNGs come back from tasks that read the pixels back and encode them
/// off the UI thread; what a caller gets is the same image as before.
#[test]
fn screenshots_answer_a_png_of_the_expected_size() {
    let mut editor = TestEditor::new();
    place(&mut editor, "generator.fs", Pos2::ZERO);

    let sized = png_dimensions(editor.run_command(commands::render::Image {
        size: commands::render::RequestedSize {
            width: 7,
            height: 5,
        },
    }));
    assert_eq!(sized, (7, 5));

    let (width, height) = png_dimensions(editor.run_command(commands::preview::Screenshot));
    assert!(width > 0 && height > 0);

    let window = png_dimensions(editor.run_command(commands::window::Screenshot));
    let pixels_per_point = editor.ui().ctx.pixels_per_point();
    assert_eq!(
        window,
        (
            (1280.0 * pixels_per_point) as u32,
            (720.0 * pixels_per_point) as u32
        )
    );
}

fn png_dimensions(completion: utils::Result<CommandCompletion>) -> (u32, u32) {
    let CommandCompletion::Done(CommandOutput::Image(png)) = completion.unwrap() else {
        panic!("a screenshot answers an image");
    };
    image::load_from_memory(&png).unwrap().dimensions()
}
