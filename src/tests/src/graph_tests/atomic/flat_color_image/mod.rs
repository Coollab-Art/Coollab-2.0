//! `DtnFlatColorImage` alone: the whole render size filled with one colour, which
//! a variant drives through a `color` variable.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let color = graph.add_node(DtnVariable::<DtyColor>::new(
        VariableId("color".to_owned()),
        NamedVariable {
            name: "color".to_owned(),
            value: ValueWithMetadata::Color(
                ColorValue::new(1., 0.5, 0., 1.),
                ColorMetadata::default(),
            ),
        },
    ));
    let flat_color = {
        let mut flat_color = DtnFlatColorImage::new();
        flat_color.color.connect(color);
        flat_color.size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(flat_color)
    };
    graph.set_output(flat_color);
    Ok(Box::new(graph))
}
