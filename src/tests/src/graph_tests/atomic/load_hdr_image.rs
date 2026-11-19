//! An HDR file holds linear light: shown, it is encoded to sRGB on the way out,
//! so its midtones read as the photo shows them rather than too dark.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use slots::prelude::*;
use std::path::Path;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let load_image =
        {
            let mut load_image = DtnLoadImage::new();
            load_image.path.connect(
                graph.add_node(DtnConstant::new(PathValue::new(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("src/model_tests/spruit_sunrise_1k_HDR.hdr"),
                ))),
            );
            graph.add_node(load_image)
        };

    graph.set_output(load_image);
    Ok(Box::new(graph))
}
