//! `DtnFloatToText` alone under `FloatTextFormat::Decimals(3)`, so the pair with
//! `float_to_text_shortest` covers both formats. Same one-node graph as that one;
//! only the format differs, since a variant overrides variables and cannot reach
//! config baked at construction.

use crate::Result;
use crate::apply_variable_overrides::test_stored_read;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let value = graph.add_node(test_stored_read::<DtyNumber>(
        "value",
        "value",
        ValueWithMetadata::Number(NumberValue(2.5), NumberMetadata::default()),
    ));

    let mut text = DtnFloatToText::new(FloatTextFormat::Decimals(3));
    text.float.connect(value);
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}
