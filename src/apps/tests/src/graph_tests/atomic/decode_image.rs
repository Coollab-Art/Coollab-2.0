use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use std::sync::Arc;

/// Decodes bytes baked into the graph rather than read from disk - the path a
/// glTF's embedded textures take. Should render identically to `load_image`,
/// which reaches the same `DtnDecodeImage` through `DtnLoadFile`.
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let bytes = graph.add_node(DtnEmbeddedFile::new(Arc::new(
        include_bytes!("../../../test-images/test_pattern_horizontal.png").to_vec(),
    )));
    let decode = {
        let mut decode = DtnDecodeImage::new();
        decode.data.connect(bytes);
        graph.add_node(decode)
    };
    graph.set_output(decode);
    Ok(Box::new(graph))
}
