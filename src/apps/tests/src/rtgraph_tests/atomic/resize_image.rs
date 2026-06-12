use super::super::new_graph;
use crate::Result;
use runtime_desc::prelude::*;
use values::prelude::*;
use variables::prelude::*;

// Source image paths are relative to the crate root, which the runner pins as
// the working directory at startup (see `main`), so they're machine-portable -
// an absolute path couldn't be committed to the json5.
const SOURCE_HORIZONTAL: &str = "test-images/test_pattern_horizontal.png";

pub fn test() -> Result<RuntimeGraphDesc> {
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
            value: ResizePlacement::Fit.to_value_with_metadata(),
        },
    );

    let filter_id = VariableId("filter".to_owned());
    graph.add_variable(
        filter_id.clone(),
        NamedVariable {
            name: "filter".to_owned(),
            value: ResizeFilter::Linear.to_value_with_metadata(),
        },
    );

    let load_image_index = graph.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some("test pattern".to_owned()),
        path: DataSource::Variable(source_id),
        is_hot_reloaded: false,
    }));
    let resize_index = graph.add_node(RuntimeNodeDesc::ResizeImage(RtnResizeImageDesc {
        label: Some("resize image".to_owned()),
        input_node: load_image_index,
        target_size: ResizeTarget::RenderSize,
        behaviour: ResizeBehaviourDesc {
            placement: DataSource::Variable(placement_id),
            filter: DataSource::Variable(filter_id),
        },
    }));
    graph.set_output_node_index(resize_index);
    Ok(graph)
}
