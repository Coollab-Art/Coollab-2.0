use super::super::{horizontal_pattern, new_graph, small_pattern, vertical_pattern};
use crate::Result;
use crate::test_config_json::TestCase;
use runtime_desc::prelude::*;
use utils::ImageSize;
use variables::prelude::VariableId;

pub fn test(case: &TestCase) -> Result<RuntimeGraphDesc> {
    let source_path = match case_str(case, "source")? {
        "horizontal" => horizontal_pattern(),
        "vertical" => vertical_pattern(),
        "small" => small_pattern(),
        other => return Err(format!("unknown source '{other}'")),
    };
    let placement = match case_str(case, "placement")? {
        "Fit" => ResizePlacement::Fit,
        "FitX" => ResizePlacement::FitX,
        "FitY" => ResizePlacement::FitY,
        "Stretch" => ResizePlacement::Stretch,
        other => return Err(format!("unknown placement '{other}'")),
    };
    let filter = match case_str(case, "filter")? {
        "Linear" => ResizeFilter::Linear,
        "Nearest" => ResizeFilter::Nearest,
        other => return Err(format!("unknown filter '{other}'")),
    };

    let mut graph = new_graph();
    let load_image_index = graph.add_node(RuntimeNodeDesc::LoadImage(RtnLoadImageDesc {
        label: Some("test pattern".to_owned()),
        path: source_path,
        is_hot_reloaded: false,
    }));
    // Resize to the case's render size so the node's output is the final output
    // (the runtime's output-boundary fit is then a no-op and the reference image
    // reflects this node's placement/filter directly).
    let resize_index = graph.add_node(RuntimeNodeDesc::ResizeImage(RtnResizeImageDesc {
        label: Some("resize image".to_owned()),
        input_node: load_image_index,
        target_size: ImageSize {
            width: case.width, // TODO once we do the variable refactor and stop building one graph per case, we need to get the render size via a pin (plug the RenderSize node into it ?) Need to decide how we get rendersize (simplify buffer creation which hardcodes rendersize as one of the options)
            height: case.height,
        },
        behaviour: ResizeBehaviour { placement, filter },
    }));
    graph.set_output_node_index(resize_index);
    Ok(graph)
}

fn case_str<'a>(case: &'a TestCase, key: &str) -> Result<&'a str> {
    case.variables
        .get(&VariableId(key.to_owned()))
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("test case missing string variable '{key}'"))
}
