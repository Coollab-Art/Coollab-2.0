//! Graph tests for the conversions a wire carries (`slots::Conversion`),
//! built as the lowering of a UiGraph builds them: an explicit conversion
//! HirNode between the producer and the input it feeds.

use crate::graph_tests;

graph_tests!(
    converted_image_is_opaque_past_its_extent(check),
    converted_image_keeps_its_texels(check),
    converted_image_keeps_what_it_is_outside,
    image_composited_by_its_reader_past_its_extent(check),
    remapped_level,
    tonemapped_hdr_image
);
