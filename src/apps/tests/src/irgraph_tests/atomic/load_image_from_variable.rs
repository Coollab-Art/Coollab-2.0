use super::super::horizontal_pattern;
use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

// Drives the LoadImage path pin from a variable (rather than a constant), so the
// path is resolved through the blackboard at preload + execute time.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();
    let mut ctx = IrConstructionCtx::default();

    let path_id = VariableId("image_path".to_owned());
    ctx.register_variable(
        path_id.clone(),
        NamedVariable {
            name: "image path".to_owned(),
            value: ValueWithMetadata::Path(
                PathValue::new(horizontal_pattern()),
                PathMetadata::default(),
            ),
        },
    );

    let path = graph.add_node(IrnVariable::<DtyPath>::new(path_id));
    let load_image = {
        let mut load_image = IrnLoadImage::new();
        load_image.input_pins.path.connect(path);
        graph.add_node(load_image)
    };
    graph.set_output(load_image);
    Ok(ctx.finish(graph))
}
