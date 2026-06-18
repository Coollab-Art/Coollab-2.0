use super::super::{horizontal_pattern, new_graph};
use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::prelude::*;
use values::prelude::*;
use variables::prelude::*;

// Drives the LoadImage path pin from a variable (rather than a constant), so the
// path is resolved through the blackboard at preload + execute time.
pub fn test() -> Result<IrGraph> {
    let mut graph = new_graph();

    let path_id = VariableId("image_path".to_owned());
    graph.add_variable(
        path_id.clone(),
        NamedVariable {
            name: "image path".to_owned(),
            value: ValueWithMetadata::Path(
                PathValue::new(horizontal_pattern()),
                PathMetadata::default(),
            ),
        },
    );

    let path = graph.add_node(IrnVariable::<data_type::Path>::new(path_id));
    let mut load = IrnLoadImage::new(false);
    load.path.connect_raw(path);
    let load_image = graph.add_node(load);
    graph.set_output(load_image);
    Ok(graph)
}
