//! Atomic IrnGraph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). Combined-
//! feature tests go in `../complex/` instead.

use crate::irgraph_tests;

irgraph_tests!(
    flat_color,
    load_image,
    load_image_from_variable,
    resize_image,
    resize_image_fixed,
    frame_history_delay,
    frame_history_difference,
    text,
    text_align_center,
    text_align_justified,
    text_align_justified_font,
    text_align_right,
    text_atlas,
    text_font,
    text_letter_spacing,
    text_letter_spacing_justified,
    text_line_height_double,
    text_line_height_tight,
    text_word_wrap,
    text_empty,
    text_letter_spacing_negative,
    text_word_overflow,
    text_markdown,
    text_markdown_font,
    text_animation,
    text_animation_rotate,
    text_animation_combined,
);
