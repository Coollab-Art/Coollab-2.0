//! The switcher shows the clip in the column its `selection` pin names, and
//! nothing else runs. Three flat-colour clips make which one is on screen
//! readable at a glance: red, green, blue.
//!
//! `empty_cell` names column 3, which holds no clip: an empty cell keeps what
//! the switcher shows, here nothing yet, on its first frame. Keeping a clip
//! shown is the runtime's unit tests' (`op_switcher.rs`).

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::{DtyInteger, WhileHidden};
use runtime::{AuthoredId, Key};
use slots::EditingSpec;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let mut switcher = HirSwitcher::new();
    switcher
        .selection
        .connect(graph.add_parameter_with_default::<DtyInteger>(
            "selection",
            Value::Integer(IntegerValue(0)),
            EditingSpec::default(),
        ));
    for (color, column) in [
        ColorValue::new(0.9, 0.1, 0.1, 1.0),
        ColorValue::new(0.1, 0.9, 0.1, 1.0),
        ColorValue::new(0.1, 0.1, 0.9, 1.0),
    ]
    .into_iter()
    .zip(0_u64..)
    {
        let id = AuthoredId::new(0, column);
        switcher.add_column(id)?;
        switcher.add_clip(
            id,
            Key::of(&column),
            WhileHidden::Resume,
            Box::new(flat_color_scene(color)),
        )?;
    }

    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);
    Ok(Box::new(graph))
}

/// One scene: a single colour filling the render size.
fn flat_color_scene(color: ColorValue) -> HirGraph {
    let mut scene = HirGraph::new();
    let mut flat_color = HirFlatColorImage::new();
    flat_color
        .color
        .connect(scene.add_node(HirConstant::new(color)));
    flat_color.size.connect(scene.render_size());
    let image = scene.add_node(flat_color);
    scene.set_output(image);
    scene
}
