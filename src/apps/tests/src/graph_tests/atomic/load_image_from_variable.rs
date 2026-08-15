//! `DtnLoadImage` with its `path` pin driven by a *variable* rather than a
//! constant, so the path is resolved through the blackboard at execute time.
//! Renders the same picture as `load_image`.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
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
