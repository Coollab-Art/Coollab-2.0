//! A 16-bit PNG, a grey ramp from 0.50 to 0.52 across its 128 pixels,
//! blurred by a Shadertoy reading it in `iChannel0`, then stretched by a
//! second Shadertoy from those greys to black to white: a smooth ramp, in
//! fine steps. The blur renders in what its channel holds, 16-bit floats
//! (what a 16-bit file decodes to), so the subtle ramp crosses it with its
//! precision: were the blur to render in 8 bits, it would hold 6 greys,
//! stretched into wide bands. `gradient.png` is the one of
//! `coollab/graph/sixteen_bits_through_isf_blur`, which proves the same of an
//! ISF.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use compiler::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::DtyColorImage;
use shadertoy::DtnShadertoy;
use slots::prelude::*;
use std::path::Path;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let gradient = load_gradient(&mut graph);
    let blurred = shadertoy_reading(&mut graph, BLUR, gradient)?;
    let stretched = shadertoy_reading(&mut graph, STRETCH, blurred)?;
    graph.set_output(stretched);
    Ok(Box::new(graph))
}

/// A 5x5 box blur of its channel.
const BLUR: &str = r"
void mainImage(out vec4 color, in vec2 coord) {
    vec4 sum = vec4(0.0);
    for (int x = -2; x <= 2; x++) {
        for (int y = -2; y <= 2; y++) {
            sum += texture(iChannel0, (coord + vec2(float(x), float(y))) / iResolution.xy);
        }
    }
    color = sum / 25.0;
}
";

/// Stretches the greys between 0.50 and 0.52 of its channel to black to
/// white.
const STRETCH: &str = r"
void mainImage(out vec4 color, in vec2 coord) {
    float grey = texture(iChannel0, coord / iResolution.xy).r;
    color = vec4(vec3((grey - 0.50) / 0.02), 1.0);
}
";

fn load_gradient(graph: &mut DataGraph) -> OutputPin<TypedAtConstruction> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/graph_tests/shadertoy/sixteen_bits_through_blur/gradient.png");
    let mut image = DtnLoadImage::new();
    image
        .path
        .connect(graph.add_node(DtnConstant::new(PathValue::new(path))));
    graph.add_node(image)
}

/// The Shadertoy of `code`, reading `image` in `iChannel0`.
fn shadertoy_reading(
    graph: &mut DataGraph,
    code: &str,
    image: impl IntoOutputPin,
) -> Result<OutputPin<DtyColorImage>> {
    let mut shadertoy = DtnShadertoy::new(code)?;
    shadertoy
        .input_pin("channel_0")?
        .connect(image.into_output_pin())?;
    Ok(graph.add_node(shadertoy))
}
