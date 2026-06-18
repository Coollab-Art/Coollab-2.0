use super::super::new_graph;
use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

// Source image paths are relative to the crate root, which the runner pins as
// the working directory at startup (see `main`), so they're machine-portable -
// an absolute path couldn't be committed to the json5.
const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";

pub fn test() -> Result<IrGraph> {
    let mut graph = new_graph();

    let source_id = VariableId("source".to_owned());
    graph.add_variable(
        source_id.clone(),
        NamedVariable {
            name: "source".to_owned(),
            value: ValueWithMetadata::Path(
                PathValue::new(SOURCE_HORIZONTAL),
                PathMetadata::default(),
            ),
        },
    );

    let placement_id = VariableId("placement".to_owned());
    graph.add_variable(
        placement_id.clone(),
        NamedVariable {
            name: "placement".to_owned(),
            value: ResizePlacement::Fit.into(),
        },
    );

    let filter_id = VariableId("filter".to_owned());
    graph.add_variable(
        filter_id.clone(),
        NamedVariable {
            name: "filter".to_owned(),
            value: ResizeFilter::Linear.into(),
        },
    );

    let source = graph.add_node(IrnVariable::<data_type::Path>::new(source_id));
    let mut load = IrnLoadImage::new(false);
    load.label = Some("test pattern".to_owned());
    load.path.connect_raw(source);
    let load_image = graph.add_node(load);

    let placement = graph.add_node(IrnVariable::<data_type::Enum>::new(placement_id));
    let filter = graph.add_node(IrnVariable::<data_type::Enum>::new(filter_id));
    let render_size = graph.add_node(IrnRenderSize);
    let mut resize = IrnResizeImage::new();
    resize.image.connect_raw(load_image);
    resize.placement.connect_raw(placement);
    resize.filter.connect_raw(filter);
    resize.target_size.connect(render_size);
    let resize = graph.add_node(resize);
    graph.set_output(resize);
    Ok(graph)
}
