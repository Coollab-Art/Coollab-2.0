use super::super::{horizontal_pattern, new_graph};
use crate::Result;
use runtime_desc::prelude::*;
use values::prelude::{PathValue, Value};

pub fn test() -> Result<RuntimeGraphDesc> {
    let mut graph = new_graph();
    let load_image_index = graph.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some("test image".to_owned()),
        path: DataSource::Constant(Value::Path(PathValue::new(horizontal_pattern()))),
        is_hot_reloaded: false,
    }));
    graph.set_output_node_index(load_image_index);
    Ok(graph)
}
