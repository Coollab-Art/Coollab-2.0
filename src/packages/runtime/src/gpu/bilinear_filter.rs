//! The one bilinear filter written by hand in WGSL, from four `textureLoad`s, which a blit, a mip
//! level and a function reading an image compose: a hardware sampler quantizes the bilinear
//! fraction with vendor-specific precision, so its filtering differs from one GPU to the next
//! (`132-Texture Sampling and VVISF Parity.md`).

use crate::image_data::Outside;
use slots::EnumValueBridge;

/// What a filter reads past a texture's edges.
#[derive(Clone, Copy)]
pub enum FilterOutside<'a> {
    /// The same for every texel the shader filters: a blit's and a mip level's clamp.
    Fixed(Outside),
    /// Read as the shader runs: `position`, a WGSL `i32` expression of the position of an
    /// [`Outside`] option among its options (`EnumValueBridge::variants`), compared with
    /// `constant(option)`, the WGSL constant of each option's position; `transparent_texel`, a
    /// WGSL `vec4<f32>` expression of the texel it holds past its edges where it is transparent
    /// there (`ImageSpan::transparent_texel`).
    Read {
        position: &'a str,
        constant: &'a dyn Fn(Outside) -> String,
        transparent_texel: &'a str,
    },
}

/// WGSL statements binding `filtered`, a `vec4<f32>`, the level `level` of the texture `texture`
/// bilinearly filtered at `uv` - from (0, 0) at its top left corner to (1, 1) at its bottom
/// right, texel centres at half-integers once scaled to its size - what lies past its edges read
/// as `outside` says: a transparent texel (zero, unless `outside` reads another), its mirrored or
/// repeated copies, or its edge. Its taps past
/// an edge are filtered as any other, so the edge is filtered, never cut. Each of the four texels
/// is first passed through `per_texel`, which writes the WGSL expression of a texel from the name
/// of the raw one: what the filter mixes, a colour in premultiplied light for one. `uv` and
/// `level` are WGSL expressions; the statements declare locals of their own, which the caller's
/// must not shadow (`filter_*`).
pub fn bilinear_filter_wgsl(
    texture: &str,
    uv: &str,
    level: &str,
    outside: FilterOutside,
    per_texel: impl Fn(&str) -> String,
) -> String {
    let mut wgsl = format!(
        r"    let filter_size = vec2<i32>(textureDimensions({texture}, {level}));
    let filter_at = {uv} * vec2<f32>(filter_size) - 0.5;
    let filter_base = floor(filter_at);
    let filter_blend = filter_at - filter_base;
    let filter_last = filter_size - vec2<i32>(1);
"
    );
    let mix = "mix(mix(filter_low_left, filter_low_right, filter_blend.x), mix(filter_high_left, filter_high_right, filter_blend.x), filter_blend.y)";
    match outside {
        FilterOutside::Fixed(outside) => {
            wgsl += &taps_wgsl(texture, level, outside, "vec4<f32>(0.0)", &per_texel);
            wgsl += &format!("    let filtered = {mix};\n");
        }
        // `filter_outside` is uniform: only the chosen option's taps are loaded.
        FilterOutside::Read {
            position,
            constant,
            transparent_texel,
        } => {
            wgsl +=
                &format!("    var filtered: vec4<f32>;\n    let filter_outside = {position};\n");
            let options = Outside::variants();
            for (index, option) in options.iter().enumerate() {
                let branch = match index {
                    0 => format!("if filter_outside == {}", constant(*option)),
                    _ if index + 1 == options.len() => "else".to_owned(),
                    _ => format!("else if filter_outside == {}", constant(*option)),
                };
                wgsl += &format!(
                    "    {branch} {{\n{}    filtered = {mix};\n    }}\n",
                    taps_wgsl(texture, level, *option, transparent_texel, &per_texel)
                );
            }
        }
    }
    wgsl
}

/// The statements binding the four texels `filter_low_left` to `filter_high_right` a filter mixes,
/// past the edges read as `outside` says, `transparent_texel` there where it is transparent.
fn taps_wgsl(
    texture: &str,
    level: &str,
    outside: Outside,
    transparent_texel: &str,
    per_texel: &impl Fn(&str) -> String,
) -> String {
    let mut wgsl = String::new();
    for (side, raw) in [
        ("low", "vec2<i32>(filter_base)"),
        ("high", "vec2<i32>(filter_base) + vec2<i32>(1)"),
    ] {
        // Bound first: an expression of `raw` would bind tighter to its last term.
        wgsl += &format!("    let filter_{side}_raw = {raw};\n");
        wgsl += &match outside {
            Outside::Clamp => format!(
                "    let filter_{side} = clamp(filter_{side}_raw, vec2<i32>(0), filter_last);\n"
            ),
            Outside::Transparent => format!(
                r"    let filter_{side}_in = filter_{side}_raw >= vec2<i32>(0) & filter_{side}_raw < filter_size;
    let filter_{side} = clamp(filter_{side}_raw, vec2<i32>(0), filter_last);
"
            ),
            Outside::Repeat => format!(
                "    let filter_{side} = ((filter_{side}_raw % filter_size) + filter_size) % filter_size;\n"
            ),
            Outside::Mirror => format!(
                r"    let filter_{side}_folded = ((filter_{side}_raw % (2 * filter_size)) + 2 * filter_size) % (2 * filter_size);
    let filter_{side} = select(filter_{side}_folded, 2 * filter_size - vec2<i32>(1) - filter_{side}_folded, filter_{side}_folded >= filter_size);
"
            ),
        };
    }
    let corners = [
        ("filter_low_left", "filter_low", ("low", "low")),
        (
            "filter_low_right",
            "vec2<i32>(filter_high.x, filter_low.y)",
            ("high", "low"),
        ),
        (
            "filter_high_left",
            "vec2<i32>(filter_low.x, filter_high.y)",
            ("low", "high"),
        ),
        ("filter_high_right", "filter_high", ("high", "high")),
    ];
    if outside == Outside::Transparent {
        // Weighted by its alpha: a transparent one is nothing, whatever `per_texel` makes of it -
        // an opaque image's conversion setting its alpha to 1.
        wgsl += &format!(
            "    let filter_transparent = {} * {transparent_texel}.a;\n",
            per_texel(transparent_texel)
        );
    }
    for (name, texel, (x, y)) in corners {
        let raw = format!("{name}_raw");
        let texel_wgsl = per_texel(&raw);
        let value = match outside {
            Outside::Transparent => format!(
                "select(filter_transparent, {texel_wgsl}, filter_{x}_in.x && filter_{y}_in.y)"
            ),
            Outside::Mirror | Outside::Repeat | Outside::Clamp => texel_wgsl,
        };
        wgsl += &format!(
            "    let {raw} = textureLoad({texture}, {texel}, {level});\n    let {name} = {value};\n"
        );
    }
    wgsl
}
