//! The one bilinear filter written by hand in WGSL, from four `textureLoad`s, which a blit, a mip
//! level and a function reading an image compose: a hardware sampler quantizes the bilinear
//! fraction with vendor-specific precision, so its filtering differs from one GPU to the next
//! (`132-Texture Sampling and VVISF Parity.md`).

use slots::Outside;

/// WGSL statements binding `filtered`, the level `level` of the texture `texture` bilinearly
/// filtered at `uv` - from (0, 0) at its top left corner to (1, 1) at its bottom right, texel
/// centres at half-integers once scaled to its size - clamped to its edges. Each of the four
/// texels is first passed through `per_texel`, which writes the WGSL expression of a texel from
/// the name of the raw one: what the filter mixes, a colour in premultiplied light for one.
/// `uv` and `level` are WGSL expressions; the statements declare locals of their own, which the
/// caller's must not shadow (`filter_*`).
pub fn bilinear_filter_wgsl(
    texture: &str,
    uv: &str,
    level: &str,
    per_texel: impl Fn(&str) -> String,
) -> String {
    let corners = [
        ("filter_low_left", "filter_low"),
        ("filter_low_right", "vec2<i32>(filter_high.x, filter_low.y)"),
        ("filter_high_left", "vec2<i32>(filter_low.x, filter_high.y)"),
        ("filter_high_right", "filter_high"),
    ];
    let mut wgsl = format!(
        r"    let filter_size = vec2<i32>(textureDimensions({texture}, {level}));
    let filter_at = {uv} * vec2<f32>(filter_size) - 0.5;
    let filter_base = floor(filter_at);
    let filter_blend = filter_at - filter_base;
    let filter_last = filter_size - vec2<i32>(1);
    let filter_low = clamp(vec2<i32>(filter_base), vec2<i32>(0), filter_last);
    let filter_high = clamp(vec2<i32>(filter_base) + vec2<i32>(1), vec2<i32>(0), filter_last);
"
    );
    for (name, texel) in corners {
        let raw = format!("{name}_raw");
        wgsl += &format!(
            "    let {raw} = textureLoad({texture}, {texel}, {level});\n    let {name} = {};\n",
            per_texel(&raw)
        );
    }
    wgsl += "    let filtered = mix(mix(filter_low_left, filter_low_right, filter_blend.x), mix(filter_high_left, filter_high_right, filter_blend.x), filter_blend.y);\n";
    wgsl
}

/// [`bilinear_filter_wgsl`], what lies past the texture's edges read as `outside` says - a WGSL
/// `i32` expression, the number a shader reads `slots::Outside` as (`Outside::shader_index`):
/// nothing (zero), the texture's mirrored or repeated copies, or its edge. Its taps past an edge
/// are filtered as any other, so the edge is filtered, never cut.
pub fn bilinear_filter_outside_wgsl(
    texture: &str,
    uv: &str,
    level: &str,
    outside: &str,
    per_texel: impl Fn(&str) -> String,
) -> String {
    let index = |outside: Outside| outside.shader_index();
    let mut wgsl = format!(
        r"    let filter_size = vec2<i32>(textureDimensions({texture}, {level}));
    let filter_at = {uv} * vec2<f32>(filter_size) - 0.5;
    let filter_base = floor(filter_at);
    let filter_blend = filter_at - filter_base;
    let filter_last = filter_size - vec2<i32>(1);
    let filter_period = 2 * filter_size;
    let filter_outside = {outside};
"
    );
    for (axis, raw) in [
        ("low", "vec2<i32>(filter_base)".to_owned()),
        ("high", "vec2<i32>(filter_base) + vec2<i32>(1)".to_owned()),
    ] {
        wgsl += &format!(
            r"    let filter_{axis}_raw = {raw};
    let filter_{axis}_in = filter_{axis}_raw >= vec2<i32>(0) & filter_{axis}_raw < filter_size;
    let filter_{axis}_repeated = ((filter_{axis}_raw % filter_size) + filter_size) % filter_size;
    let filter_{axis}_folded = ((filter_{axis}_raw % filter_period) + filter_period) % filter_period;
    let filter_{axis}_mirrored = select(filter_{axis}_folded, filter_period - vec2<i32>(1) - filter_{axis}_folded, filter_{axis}_folded >= filter_size);
    var filter_{axis} = clamp(filter_{axis}_raw, vec2<i32>(0), filter_last);
    if filter_outside == {repeat} {{ filter_{axis} = filter_{axis}_repeated; }}
    if filter_outside == {mirror} {{ filter_{axis} = filter_{axis}_mirrored; }}
",
            repeat = index(Outside::Repeat),
            mirror = index(Outside::Mirror),
        );
    }
    let corners = [
        (
            "filter_low_left",
            "filter_low",
            "filter_low_in.x && filter_low_in.y",
        ),
        (
            "filter_low_right",
            "vec2<i32>(filter_high.x, filter_low.y)",
            "filter_high_in.x && filter_low_in.y",
        ),
        (
            "filter_high_left",
            "vec2<i32>(filter_low.x, filter_high.y)",
            "filter_low_in.x && filter_high_in.y",
        ),
        (
            "filter_high_right",
            "filter_high",
            "filter_high_in.x && filter_high_in.y",
        ),
    ];
    for (name, texel, inside) in corners {
        let raw = format!("{name}_raw");
        wgsl += &format!(
            "    let {raw} = textureLoad({texture}, {texel}, {level});\n    let {name} = {} * select(1.0, f32({inside}), filter_outside == {transparent});\n",
            per_texel(&raw),
            transparent = index(Outside::Transparent),
        );
    }
    wgsl += "    let filtered = mix(mix(filter_low_left, filter_low_right, filter_blend.x), mix(filter_high_left, filter_high_right, filter_blend.x), filter_blend.y);\n";
    wgsl
}
