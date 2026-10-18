//! The switcher shows the scene its `active_scene` pin selects, and nothing
//! else runs. Three flat-colour scenes make which one is on screen readable at
//! a glance: red, green, blue.
//!
//! `wraps_out_of_range` asks for scene 3 of 3 and must show scene 0 (3 mod 3),
//! not black: the selector is a live control, and a MIDI pad with nothing
//! mapped to it must not black the output out. See `54-Switcher Node.md`.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::DtyInt;
use values::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let mut switcher = DtnSwitcher::new();
    switcher
        .active_scene
        .connect(graph.add_node(DtnVariable::<DtyInt>::new(
            VariableId("active_scene".to_owned()),
            NamedVariable {
                name: "active_scene".to_owned(),
                value: ValueWithMetadata::Int(IntValue(0), IntMetadata::default()),
            },
        )));
    switcher
        .reset_time_on_scene_change
        .connect(graph.add_node(DtnConstant::new(BoolValue(false))));
    switcher.subgraphs = vec![
        Box::new(flat_color_scene(ColorValue::new(0.9, 0.1, 0.1, 1.0))),
        Box::new(flat_color_scene(ColorValue::new(0.1, 0.9, 0.1, 1.0))),
        Box::new(flat_color_scene(ColorValue::new(0.1, 0.1, 0.9, 1.0))),
    ];

    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);
    Ok(Box::new(graph))
}

/// One scene: a single colour filling the render size.
fn flat_color_scene(color: ColorValue) -> DataGraph {
    let mut scene = DataGraph::new();
    let mut flat_color = DtnFlatColorImage::new();
    flat_color
        .color
        .connect(scene.add_node(DtnConstant::new(color)));
    flat_color.size.connect(scene.add_node(DtnRenderSize));
    let image = scene.add_node(flat_color);
    scene.set_output(image);
    scene
}
