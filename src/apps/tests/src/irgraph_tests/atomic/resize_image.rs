use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();
    let mut ctx = IrConstructionCtx::default();

    let source_id = VariableId("source".to_owned());
    ctx.register_variable(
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
    ctx.register_variable(
        placement_id.clone(),
        NamedVariable {
            name: "placement".to_owned(),
            value: ResizePlacement::Fit.into(),
        },
    );

    let filter_id = VariableId("filter".to_owned());
    ctx.register_variable(
        filter_id.clone(),
        NamedVariable {
            name: "filter".to_owned(),
            value: InterpolationFilter::Linear.into(),
        },
    );

    let load_image = {
        let mut load = IrnLoadImage::new(false);
        load.label = Some("test pattern".to_owned());
        load.input_pins
            .path
            .connect(graph.add_node(IrnVariable::<dtype::Path>::new(source_id)));
        graph.add_node(load)
    };

    let resize = {
        let mut resize = IrnResizeImage::default();
        resize.input_pins.image.connect(load_image);
        resize
            .input_pins
            .placement
            .connect(
                graph.add_node(IrnVariable::<dtype::Enum<ResizePlacement>>::new(
                    placement_id,
                )),
            );
        resize
            .input_pins
            .filter
            .connect(
                graph.add_node(IrnVariable::<dtype::Enum<InterpolationFilter>>::new(
                    filter_id,
                )),
            );
        resize
            .input_pins
            .target_size
            .connect(graph.add_node(IrnRenderSize));
        graph.add_node(resize)
    };

    graph.set_output(resize);
    Ok(ctx.finish(graph))
}
