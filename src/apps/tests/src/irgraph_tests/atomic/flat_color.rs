use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();
    let mut ctx = IrConstructionCtx::default();

    let color_id = VariableId("color".to_owned());
    ctx.register_variable(
        color_id.clone(),
        NamedVariable {
            name: "color".to_owned(),
            value: ValueWithMetadata::Color(
                ColorValue {
                    r: 1.,
                    g: 0.5,
                    b: 0.,
                    a: 1.,
                },
                ColorMetadata::default(),
            ),
        },
    );

    let color = graph.add_node(IrnVariable::<DtyColor>::new(color_id));
    let flat_color = {
        let mut flat_color = IrnFlatColor::new();
        flat_color.input_pins.color.connect(color);
        flat_color
            .input_pins
            .size
            .connect(graph.add_node(IrnRenderSize));
        graph.add_node(flat_color)
    };
    graph.set_output(flat_color);
    Ok(ctx.finish(graph))
}
