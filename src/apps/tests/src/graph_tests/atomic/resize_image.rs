use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image.label = Some("test pattern".to_owned());
        load_image
            .path
            .connect(graph.add_node(DtnVariable::<DtyPath>::new(
                VariableId("source".to_owned()),
                NamedVariable {
                    name: "source".to_owned(),
                    value: ValueWithMetadata::Path(
                        PathValue::new(SOURCE_HORIZONTAL),
                        PathMetadata::default(),
                    ),
                },
            )));
        graph.add_node(load_image)
    };

    let resize = {
        let mut resize = DtnResizeImage::new();
        resize.image.connect(load_image);
        resize
            .placement
            .connect(graph.add_node(DtnVariable::<DtyResizePlacement>::new(
                VariableId("placement".to_owned()),
                NamedVariable {
                    name: "placement".to_owned(),
                    value: ResizePlacement::Fit.into(),
                },
            )));
        resize
            .filter
            .connect(graph.add_node(DtnVariable::<DtyInterpolationFilter>::new(
                VariableId("filter".to_owned()),
                NamedVariable {
                    name: "filter".to_owned(),
                    value: InterpolationFilter::Linear.into(),
                },
            )));
        resize.target_size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(resize)
    };

    graph.set_output(resize);
    Ok(Box::new(graph))
}
