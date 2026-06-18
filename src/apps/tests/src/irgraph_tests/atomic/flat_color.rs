use super::super::new_graph;
use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<IrGraph> {
    let mut graph = new_graph();

    let color_id = VariableId("color".to_owned());
    graph.add_variable(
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

    let color = graph.add_node(IrnVariable::<data_type::Color>::new(color_id));
    let mut flat_color = IrnFlatColor::new();
    flat_color.color.connect_raw(color);
    let flat_color = graph.add_node(flat_color);
    graph.set_output(flat_color);
    Ok(graph)
}
