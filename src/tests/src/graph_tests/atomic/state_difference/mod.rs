//! End-to-end exercise of an image state's read/write split: a producer (a disk
//! moving left->right with `iFrame`) is written by `DtnStateWrite`, and an ISF
//! shader with two image inputs outputs the difference between the current frame
//! (the producer directly) and `DtnStateRead(steps_ago = 1)` (last frame). The
//! result is the disk's moving edges (two crescents) - which only renders right
//! if the read serves the genuine previous frame. The first frame (no last frame
//! yet, differenced against the transparent initial value) shows the whole disk.

use crate::Result;
use crate::test_definition::InTask;
use compiler::data_graph::*;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use isf::IsfSource;
use runtime::operations::prelude::{DtyImage, StateId};
use scene_format::{CallableScene, SceneId};
use shadertoy::DtnShadertoy;
use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use tasks::TaskContext;
use values::prelude::*;

/// In a task: the difference is a scene, placed once it compiled.
pub fn test() -> InTask {
    InTask::new(|task| async move { build(&task).await })
}

async fn build(task: &TaskContext) -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Producer: a white disk on black background, its centre moving left->right with iFrame.
    let moving_disk = graph.add_node(DtnShadertoy::new(
        r"
    void mainImage(out vec4 color, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float center_x = fract(float(iFrame) * 0.1);
    float dist = distance(uv, vec2(center_x, 0.5));
    color = vec4(vec3(step(dist, 0.15)), 1.0);
    }",
    ));

    // Each frame; we only ever read 1 step ago. Transparent before anything
    // was written (frame 0).
    let state = StateSpec::<DtyImage>::new(
        StateId(0),
        NonZeroUsize::MIN,
        flat_color_initial(ColorValue::TRANSPARENT),
    );
    {
        let mut write = DtnStateWrite::new(&state);
        write.next.connect(moving_disk);
        graph.add_node(write);
    }

    // Read last frame.
    let previous_frame = {
        let mut previous_frame = DtnStateRead::new(&state);
        previous_frame
            .steps_ago
            .connect(graph.add_node(DtnConstant::new(IntValue(1))));
        graph.add_node(previous_frame)
    };

    let difference = {
        let scene = CallableScene::from_source(
            SceneId::from_raw(0),
            "difference.fs",
            0,
            IsfSource {
                fragment: r#"
/*{
"INPUTS": [
    { "NAME": "current", "TYPE": "image" },
    { "NAME": "previous", "TYPE": "image" }
]
}*/
void main() {
    vec4 current_color = IMG_THIS_PIXEL(current);
    vec4 previous_color = IMG_THIS_PIXEL(previous);
    gl_FragColor = vec4(abs(current_color.rgb - previous_color.rgb), 1.0);
}
"#
                .to_owned(),
                vertex: None,
                files: BTreeMap::new(),
            },
        );
        scene.compile(task).await?;
        let (mut difference, _) = scene.place("difference")?;
        difference.input_pin("current")?.connect(moving_disk)?;
        difference.input_pin("previous")?.connect(previous_frame)?;
        graph.add_node(difference)
    };

    graph.set_output(difference);
    Ok(Box::new(graph))
}
