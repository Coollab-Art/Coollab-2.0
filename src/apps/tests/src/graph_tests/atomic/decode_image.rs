//! Decodes bytes baked into the graph rather than read from disk - the path a
//! glTF's embedded textures take, and the only use of `DtnEmbeddedFile`. Renders
//! identically to `load_image`, which reaches the same `DtnDecodeImage` through
//! `DtnLoadFile`.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let bytes = graph.add_node(DtnEmbeddedFile::new(Arc::new(
        include_bytes!("../../../test-images/test_pattern_horizontal.png").to_vec(),
    )));

    let decode_image = {
        let mut decode_image = DtnDecodeImage::new();
        decode_image.data.connect(bytes);
        graph.add_node(decode_image)
    };

    graph.set_output(decode_image);
    Ok(Box::new(graph))
}
