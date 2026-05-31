use super::super::{horizontal_pattern, new_graph};
use crate::Result;
use crate::test_config_json::TestCase;
use runtime_desc::prelude::*;

pub fn test(_case: &TestCase) -> Result<RuntimeGraphDesc> {
    let mut graph = new_graph();
    let load_image_index = graph.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some("test image".to_owned()),
        path: horizontal_pattern(),
        is_hot_reloaded: false,
    }));
    graph.set_output_node_index(load_image_index);
    Ok(graph)
}
