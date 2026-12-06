//! End-to-end exercise of an image state's read/write split: a producer (a disk
//! moving left->right with `iFrame`) is written by `HirStateWrite`, and an ISF
//! shader with two image inputs outputs the difference between the current frame
//! (the producer directly) and `HirStateRead(steps_ago = 1)` (last frame). The
//! result is the disk's moving edges (two crescents) - which only renders right
//! if the read serves the genuine previous frame. The first frame (no last frame
//! yet, differenced against the transparent seed) shows the whole disk.

use crate::Result;
use compiler::BoundSlots;
use compiler::hir_graph::*;
use compiler::image::flat_color_initial;
use compiler::ir::UpdateRate;
use compiler::ir::*;
use isf::{IsfLevels, IsfSource};
use runtime::operations::prelude::{DtyColorImage, StateId};
use scene_format::{Scene, SceneHashes, SceneId};
use shadertoy::HirShadertoy;
use slots::prelude::*;
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    // Producer: a white disk on black background, its centre moving left->right with iFrame.
    let moving_disk = graph.add_node(HirShadertoy::new(
        r"
    void mainImage(out vec4 color, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float center_x = fract(float(iFrame) * 0.1);
    float dist = distance(uv, vec2(center_x, 0.5));
    color = vec4(vec3(step(dist, 0.15)), 1.0);
    }",
    )?);

    // Each frame; we only ever read 1 step ago. Transparent before anything
    // was written (frame 0).
    let state = StateSpec::<DtyColorImage>::new(
        StateId(0),
        NonZeroUsize::MIN,
        flat_color_initial(ColorValue::TRANSPARENT),
    );
    {
        let mut write = HirStateWrite::new(&state);
        write.next.connect(moving_disk);
        graph.add_node(write);
    }

    // Read last frame.
    let previous_frame = {
        let mut previous_frame = HirStateRead::new(&state);
        previous_frame
            .steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_node(previous_frame)
    };

    let difference = {
        let scene = Scene::from_source(
            SceneId::from_raw(0),
            "difference.fs",
            SceneHashes::of_whole_source(0),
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
                levels: IsfLevels::Picked,
            },
        );
        let (placed, _) =
            scene.place("difference", &BoundSlots::default(), UpdateRate::EveryFrame)?;
        let mut difference = placed;
        difference.input_pin("current")?.connect(moving_disk)?;
        difference.input_pin("previous")?.connect(previous_frame)?;
        graph.add_node(difference).output_pin()?
    };

    graph.set_output(difference);
    Ok(Box::new(graph))
}
