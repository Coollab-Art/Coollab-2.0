//! `DtnTextTemplate` alone, fed only by constants, so nothing but the assembly is
//! under test: literal text survives between the placeholders, a name mentioned
//! twice is one pin substituted in both places, and `{{`/`}}` come out as single
//! braces. The escaped braces are here because they are the one thing the
//! template syntax can get wrong without anything else noticing.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::pin::InputPinGroup;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let name = graph.add_node(DtnConstant::new(TextValue("Coollab".to_owned())));
    let verb = graph.add_node(DtnConstant::new(TextValue("means".to_owned())));

    let mut text = DtnTextTemplate::new("{name} {verb} it, and {name} {verb} it {{literally}}");
    text.input_pin("name")?.connect(name)?;
    text.input_pin("verb")?.connect(verb)?;
    let text = graph.add_node(text);

    graph.set_output(text);
    Ok(Box::new(graph))
}
