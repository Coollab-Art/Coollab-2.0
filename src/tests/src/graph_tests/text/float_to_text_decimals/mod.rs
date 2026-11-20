//! `DtnFloatToText` alone under `FloatTextFormat::Decimals(3)`, so the pair with
//! `float_to_text_shortest` covers both formats. Same one-node graph as that one;
//! only the format differs, since a variant gives the root's inputs and cannot
//! reach config baked at construction.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let value = graph.add_parameter_with_metadata::<DtyNumber>(
        "value",
        ValueMetadata::Number(NumberMetadata {
            default: 2.5,
            ..NumberMetadata::default()
        }),
    );

    let mut text = DtnFloatToText::new(FloatTextFormat::Decimals(3));
    text.float.connect(value);
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}
