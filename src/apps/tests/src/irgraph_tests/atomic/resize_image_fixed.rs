use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;

// Resizes to a fixed, small resolution (fed by a constant `ImageSize` pin) rather
// than the render size, so the output boundary then upscales a low-res image -
// a visibly distinct result from `resize_image` (which targets the render size).
const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();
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
            value: InterpolationFilter::Nearest.into(),
        },
    );

    let source = graph.add_node(IrnVariable::<DtyPath>::new(source_id));
    let load_image = {
        let mut load_image = IrnLoadImage::new();
        load_image.label = Some("test pattern".to_owned());
        load_image.input_pins.path.connect(source);
        graph.add_node(load_image)
    };

    let placement = graph.add_node(IrnVariable::<DtyResizePlacement>::new(placement_id));
    let filter = graph.add_node(IrnVariable::<DtyInterpolationFilter>::new(filter_id));
    let target_size = graph.add_node(IrnConstant::new(ImageSizeValue(ImageSize {
        width: 32,
        height: 24,
    })));
    let resize = {
        let mut resize = IrnResizeImage::new();
        resize.input_pins.image.connect(load_image);
        resize.input_pins.placement.connect(placement);
        resize.input_pins.filter.connect(filter);
        resize.input_pins.target_size.connect(target_size);
        graph.add_node(resize)
    };
    graph.set_output(resize);
    Ok(ctx.finish(graph))
}
