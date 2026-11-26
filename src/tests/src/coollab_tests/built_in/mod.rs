//! The built-in scenes: the table operations, each placed on a Table read from
//! a CSV, and Image pixels, placed on an image file; each shown as the
//! editor's preview shows a UiNode.

use crate::coollab_tests;

coollab_tests!(
    add_columns,
    every_then_flip_flop,
    filter_by_graph_scene,
    image_pixels,
    keep_first_rows,
    sort
);
