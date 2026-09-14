//! The 1:1 decode check: the picture is the test pattern itself, so any
//! difference here is a decoding or color-space problem rather than a rendering
//! one.
//!
//! Three sources, because the three ways of getting bytes into `DtnDecodeImage`
//! must all land on the same image - reading them from disk, baking them into
//! the graph, and resolving the path through the blackboard at execute time.
//! They share one reference, so a drift between them fails instead of quietly
//! becoming three different "correct" pictures.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::*;
use std::sync::Arc;
use values::prelude::*;
use variables::prelude::*;

/// `DtnLoadImage` fed by a constant path, output straight to the graph.
pub fn test_load_file() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load_image)
    };

    graph.set_output(load_image);
    Ok(Box::new(graph))
}

/// Decodes bytes baked into the graph rather than read from disk - the path a
/// glTF's embedded textures take, and the only use of `DtnEmbeddedFile`.
pub fn test_embedded_file() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let bytes = graph.add_node(DtnEmbeddedFile::new(Arc::new(
        include_bytes!("../../../../test-images/test_pattern_horizontal.png").to_vec(),
    )));

    let decode_image = {
        let mut decode_image = DtnDecodeImage::new();
        decode_image.data.connect(bytes);
        graph.add_node(decode_image)
    };

    graph.set_output(decode_image);
    Ok(Box::new(graph))
}

/// `DtnLoadImage` with its `path` pin driven by a *variable* rather than a
/// constant, so the path is resolved through the blackboard at execute time.
/// The variable is this source's own wiring, not a test parameter, so no variant
/// overrides it - which is exactly why the other two sources can ignore it.
pub fn test_from_variable() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let path = graph.add_node(DtnVariable::<DtyPath>::new(
        VariableId("image_path".to_owned()),
        NamedVariable {
            name: "image path".to_owned(),
            value: ValueWithMetadata::Path(
                PathValue::new(horizontal_pattern()),
                PathMetadata::default(),
            ),
        },
    ));

    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image.path.connect(path);
        graph.add_node(load_image)
    };

    graph.set_output(load_image);
    Ok(Box::new(graph))
}
