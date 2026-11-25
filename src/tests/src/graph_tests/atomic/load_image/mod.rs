//! The 1:1 decode check: the picture is the test pattern itself, so any
//! difference here is a decoding or color-space problem rather than a rendering
//! one.
//!
//! Three sources, because the three ways of getting bytes into `DtnDecodeImage`
//! must all land on the same image - reading them from disk, baking them into
//! the graph, and resolving the path through the value store at execute time.
//! They share one reference, so a drift between them fails instead of quietly
//! becoming three different "correct" pictures.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use crate::graph_tests::load_horizontal_pattern;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::*;
use runtime::{EntryDeclaration, NodeId, SceneId, ValueKey};
use slots::prelude::*;
use slots::{SlotId, SlotPath};
use std::sync::Arc;

/// `DtnLoadImage` fed by a constant path, output straight to the graph.
pub fn test_load_file() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let load_image = load_horizontal_pattern(&mut graph);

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

/// `DtnLoadImage` with its `path` pin reading an entry of the value store
/// rather than a constant, as an unwired input of a UiNode does, so the path is
/// resolved through the store at execute time. It is this source's own
/// wiring, not an input of the root, so no variant gives it - which is exactly
/// why the other two sources can ignore it.
pub fn test_from_stored_value() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // The UiNode is made up: no graph scene places it.
    let key = ValueKey::UnwiredNodeInput {
        scene: SceneId::from_raw(0),
        node: NodeId::new(0, 0),
        slot: SlotPath::of_slot(SlotId::new("path")?),
    };
    let declaration = EntryDeclaration {
        data_type: DtyPath::data_type(),
        label: "image path".to_owned(),
        default: Value::Path(PathValue::new(horizontal_pattern())),
    };
    let path = graph
        .stored_read(key, declaration)?
        .try_typed::<DtyPath>()?;

    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image.path.connect(path);
        graph.add_node(load_image)
    };

    graph.set_output(load_image);
    Ok(Box::new(graph))
}
