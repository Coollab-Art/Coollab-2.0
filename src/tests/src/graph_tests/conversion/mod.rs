//! Graph tests for the conversions a wire carries (`slots::Conversion`),
//! built as the lowering of a UiGraph builds them: an explicit conversion
//! DataNode between the producer and the input it feeds.

use crate::graph_tests;

graph_tests!(remapped_level, tonemapped_hdr_image);
