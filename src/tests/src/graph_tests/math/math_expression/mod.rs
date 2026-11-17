//! Proves `DtnMathExpression` evaluates rather than merely parses: the expression
//! mixes the three rounding functions with a division and a precedence trap
//! (`1 + 2 * 3` is 7, not 9), so a wrong evaluation order or a missing built-in
//! shows up as a different number rather than as a compile error. One input is a
//! variable, which is what lets the variants push it across the boundaries where
//! `floor`, `ceil` and `round` disagree.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let value = graph.add_node(DtnVariable::<DtyNumber>::new(
        VariableId("value".to_owned()),
        NamedVariable {
            name: "value".to_owned(),
            value: ValueWithMetadata::Number(NumberValue(2.5), NumberMetadata::default()),
        },
    ));

    let mut expression = DtnMathExpression::new(
        "floor({value}) + ceil({value}) + round({value}) + {value} / 4 + 1 + 2 * 3",
    );
    expression.input_pin("value")?.connect(value)?;
    let expression = graph.add_node(expression);

    let mut text = DtnFloatToText::new(FloatTextFormat::Decimals(4));
    text.float.connect(expression);
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}
