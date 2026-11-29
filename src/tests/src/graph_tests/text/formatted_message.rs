//! The real-life shape the text nodes exist for: a computed number dropped into a
//! sentence. Three floats reach one template through three `HirFloatToText`s
//! carrying *different* formats, which is the arrangement `float_to_text_*` and
//! `text_template` deliberately don't test - each of those covers its own node
//! alone, and none can show that the formats stay independent when several feed
//! the same template.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::*;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let label = graph.add_node(HirConstant::new(TextValue("aspect".to_owned())));
    let exact = spelled(&mut graph, 1.3333334, FloatTextFormat::Shortest);
    let rounded = spelled(&mut graph, 1.3333334, FloatTextFormat::Decimals(2));
    let whole = spelled(&mut graph, 1.3333334, FloatTextFormat::Decimals(0));

    let mut text = HirTextTemplate::new("{label}: {exact} (~{rounded}, about {whole})");
    text.input_pin("label")?.connect(label)?;
    text.input_pin("exact")?.connect(exact)?;
    text.input_pin("rounded")?.connect(rounded)?;
    text.input_pin("whole")?.connect(whole)?;
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}

fn spelled(graph: &mut HirGraph, value: f64, format: FloatTextFormat) -> OutputPin<DtyText> {
    let mut node = HirFloatToText::new(format);
    node.float
        .connect(graph.add_node(HirConstant::new(NumberValue(value))));
    graph.add_node(node)
}
