//! Tables: a Table's columns read by the HirNodes that take them, a scene
//! applied to each of its rows, the table operations, and the Table of an
//! image's pixels.

use crate::graph_tests;

graph_tests!(
    columns_positioning_discs,
    discs_sized_per_row,
    filtered_rows_positioning_discs,
    first_rows_positioning_discs,
    image_pixels,
    image_pixels_within_their_span(check)
);
