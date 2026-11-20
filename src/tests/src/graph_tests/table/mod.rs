//! Tables: a Table's columns read by the DataNodes that take them, a scene
//! applied to each of its rows, and the table operations.

use crate::graph_tests;

graph_tests!(
    columns_positioning_discs,
    discs_sized_per_row,
    filtered_rows_positioning_discs,
    first_rows_positioning_discs
);
