//! `DtnImagePixels` on the eight pixels of `test_pixels.png` (4x2: opaque white, red, yellow and
//! transparent black on top; opaque green, blue, black and transparent white below), each variant
//! keeping them another way: those with any opacity by default, the bright ones and those that are
//! not dark, all of them, every other pixel of every other row, and none - nothing is more opaque
//! than opaque. Every channel is 0 or 255, which converts to exactly 0 or 1 on every GPU, so the
//! CSVs compare exactly; a brightness threshold sits far from the luminances it splits. Each
//! row's `position` is its pixel's centre, the image 2 units tall: x at -1.5, -0.5, 0.5, 1.5, y
//! at 0.5 and -0.5; its `color` the pixel's, linear, its alpha straight. The rows come in reading
//! order on every run: the GPU writes each row of pixels from where the rows above end. The Table
//! is read back whole, so its rows are known on the CPU.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::{DtnImagePixels, DtyKeepPixelsBy, KeepPixelsBy};
use compiler::ir::*;
use runtime::operations::csv_header;
use runtime::operations::prelude::*;
use slots::prelude::*;
use slots::{EditingSpec, EnumValueBridge};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let keep_by = graph.add_parameter_with_default::<DtyKeepPixelsBy>(
        "keep_by",
        KeepPixelsBy::default_value().unwrap(),
        KeepPixelsBy::editing_spec(),
    );
    let threshold = graph.add_parameter_with_default::<DtyNumber>(
        "threshold",
        Value::Number(DtnImagePixels::DEFAULT_THRESHOLD),
        EditingSpec::default(),
    );
    let stride = graph.add_parameter_with_default::<DtyInteger>(
        "stride",
        Value::Integer(DtnImagePixels::DEFAULT_STRIDE),
        EditingSpec::default(),
    );
    let image = {
        let mut decode = DtnDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pixels.png").to_vec(),
            ))));
        graph.add_node(decode)
    };
    let pixels = {
        let mut pixels = DtnImagePixels::new()?;
        pixels.image.connect(image)?;
        pixels.keep_by.connect(keep_by);
        pixels.threshold.connect(threshold);
        pixels.stride.connect(stride);
        graph.add_node(pixels)
    };
    let table_type = pixels.data_type();
    let read_back = {
        let mut read_back = DtnReadBack::new(table_type.clone())?;
        read_back.data.connect(pixels)?;
        graph.add_node(read_back)
    };
    let read = {
        let mut read = DtnMatchOption::new(
            table_type.clone(),
            table_type.clone(),
            Box::new(identity(table_type)),
            Box::new(empty()?),
        );
        read.option.connect(read_back)?;
        graph.add_node(read)
    };
    graph.set_output(read);
    Ok(Box::new(graph))
}

/// The Table it is called with.
fn identity(table_type: DataType) -> DataGraph {
    let mut graph = DataGraph::new();
    let table = graph.add_parameter_dyn("table", table_type);
    graph.set_output(table);
    graph
}

/// What the Table reads as before its readback lands; a test waits for the readback, so it
/// never shows this.
fn empty() -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut parse = DtnParseCsv::new(DtnImagePixels::table()?)?;
    let header = csv_header(parse.schema())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(header.into_bytes()))));
    let empty = graph.add_node(parse);
    graph.set_output(empty);
    Ok(graph)
}
