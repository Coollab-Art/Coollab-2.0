//! `HirFlatColorImage` alone: the whole render size filled with one colour, which
//! a variant gives as the root's `color` input.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::EditingSpec;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let color = graph.add_parameter_with_default::<DtyColor>(
        "color",
        Value::Color(ColorValue::new(1., 0.5, 0., 1.)),
        EditingSpec::default(),
    );
    let flat_color = {
        let mut flat_color = HirFlatColorImage::new();
        flat_color.color.connect(color);
        flat_color.size.connect(graph.render_size());
        graph.add_node(flat_color)
    };
    graph.set_output(flat_color);
    Ok(Box::new(graph))
}
