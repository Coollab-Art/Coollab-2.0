//! `DtnFloatToText` alone under `FloatTextFormat::Shortest`: no trailing zeros,
//! no decimal point on a whole number. `float_to_text_decimals` is the same node
//! under the other format. Which spellings are correct is a pure function,
//! covered exhaustively by the unit tests in `op_float_to_text.rs`.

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

    let mut text = DtnFloatToText::new(FloatTextFormat::Shortest);
    text.float.connect(value);
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}
