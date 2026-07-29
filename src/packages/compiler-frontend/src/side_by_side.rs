use crate::isf;
use compiler_backend::ir::{IrConstructionCtx, IrNode};
use std::path::Path;
use utils::Result;

/// A debug/test helper node that composites `image_count` images into equal
/// vertical strips (left to right) of one output image
/// Returns a blackbox node with `image_count` image input pins named
/// `image_0`, `image_1`, etc.
pub fn side_by_side(ctx: &mut IrConstructionCtx, image_count: usize) -> Result<IrNode> {
    debug_assert!(image_count >= 2, "side_by_side needs at least two images");

    let inputs = (0..image_count)
        .map(|i| format!(r#"    {{ "NAME": "image_{i}", "TYPE": "image" }}"#))
        .collect::<Vec<_>>()
        .join(",\n");

    let branches = (0..image_count)
        .map(|i| {
            let keyword = if i == 0 { "if" } else { "else if" };
            format!(
                "    {keyword} (strip == {i}) {{ gl_FragColor = IMG_NORM_PIXEL(image_{i}, sample_uv); }}\n"
            )
        })
        .collect::<String>();

    let shader = format!(
        r#"/*{{
"INPUTS": [
{inputs}
]
}}*/
void main() {{
    float n = {image_count}.0;
    vec2 uv = isf_FragNormCoord;
    int strip = int(uv.x * n);
    vec2 sample_uv = vec2(uv.x * n - float(strip), uv.y);
    gl_FragColor = vec4(0.0);
{branches}}}
"#
    );

    isf::compile(Path::new("."), &shader, "side_by_side.fs", ctx)
}
