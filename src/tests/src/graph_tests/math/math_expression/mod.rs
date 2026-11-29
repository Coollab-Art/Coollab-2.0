//! Proves `HirMathExpression` evaluates rather than merely parses: the expression
//! mixes the three rounding functions with a division and a precedence trap
//! (`1 + 2 * 3` is 7, not 9), so a wrong evaluation order or a missing built-in
//! shows up as a different number rather than as a compile error. One input is an
//! input of the test's root, which is what lets the variants push it across the
//! boundaries where `floor`, `ceil` and `round` disagree.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::EditingSpec;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let value = graph.add_parameter_with_default::<DtyNumber>(
        "value",
        Value::Number(NumberValue(2.5)),
        EditingSpec::default(),
    );

    let mut expression = HirMathExpression::new(
        "floor({value}) + ceil({value}) + round({value}) + {value} / 4 + 1 + 2 * 3",
    );
    expression.input_pin("value")?.connect(value)?;
    let expression = graph.add_node(expression);

    let mut text = HirFloatToText::new(FloatTextFormat::Decimals(4));
    text.float.connect(expression);
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}
