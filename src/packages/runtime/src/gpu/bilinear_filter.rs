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
    /// `constant(option)`, the WGSL constant of each option's position.
    Read {
        position: &'a str,
        constant: &'a dyn Fn(Outside) -> String,
    },
}

/// WGSL statements binding `filtered`, a `vec4<f32>`, the level `level` of the texture `texture`
/// bilinearly filtered at `uv` - from (0, 0) at its top left corner to (1, 1) at its bottom
/// right, texel centres at half-integers once scaled to its size - what lies past its edges read
/// as `outside` says: a transparent texel, zero, its mirrored or repeated copies, or its edge.
/// Its taps past an edge are filtered as any other, so the edge is filtered, never cut. Each of
/// the four texels is first passed through `per_texel`, which writes the WGSL expression of a
/// texel from the name of the raw one: what the filter mixes, a colour in premultiplied light for
/// one. `uv` and `level` are WGSL expressions; the statements declare locals of their own, which
/// the caller's must not shadow (`filter_*`).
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
    // Bound first: an expression of `filter_base` would bind tighter to its last term.
    for (side, raw) in SIDES {
        wgsl += &format!("    let filter_{side}_raw = {raw};\n");
    }
    // Only the texels' coordinates, and whether they lie past an edge, depend on `outside`: the
    // texels are loaded and passed through `per_texel` once, which keeps a shader filtering
    // several images, each converting its texels, small enough for every driver to compile.
    let masked = match outside {
        FilterOutside::Fixed(outside) => {
            wgsl += &coordinates_wgsl(outside, "let ");
            matches!(outside, Outside::Transparent)
        }
        FilterOutside::Read { position, constant } => {
            wgsl += &format!(
                r"    var filter_low: vec2<i32>;
    var filter_high: vec2<i32>;
    var filter_low_in = vec2<bool>(true);
    var filter_high_in = vec2<bool>(true);
    let filter_outside = {position};
"
            );
            let options = Outside::variants();
            for (index, option) in options.iter().enumerate() {
                let branch = match index {
                    0 => format!("if filter_outside == {}", constant(*option)),
                    _ if index + 1 == options.len() => "else".to_owned(),
                    _ => format!("else if filter_outside == {}", constant(*option)),
                };
                wgsl += &format!("    {branch} {{\n{}    }}\n", coordinates_wgsl(*option, ""));
            }
            true
        }
    };
    wgsl += &taps_wgsl(texture, level, masked, &per_texel);
    wgsl += "    let filtered = mix(mix(filter_low_left, filter_low_right, filter_blend.x), mix(filter_high_left, filter_high_right, filter_blend.x), filter_blend.y);\n";
    wgsl
}

/// The two rows and columns of texels a filter reads, from the one before `filter_at` to the one
/// after.
const SIDES: [(&str, &str); 2] = [
    ("low", "vec2<i32>(filter_base)"),
    ("high", "vec2<i32>(filter_base) + vec2<i32>(1)"),
];

/// The statements setting `filter_low` and `filter_high`, the texels read for the raw ones past
/// the edges as `outside` says, each statement starting with `binding` (`let ` or an assignment's
/// nothing); and for `Outside::Transparent`, `filter_low_in` and `filter_high_in`, whether the raw
/// ones lie inside.
fn coordinates_wgsl(outside: Outside, binding: &str) -> String {
    let mut wgsl = String::new();
    for (side, _) in SIDES {
        wgsl += &match outside {
            Outside::Clamp => format!(
                "    {binding}filter_{side} = clamp(filter_{side}_raw, vec2<i32>(0), filter_last);\n"
            ),
            Outside::Transparent => format!(
                r"    {binding}filter_{side}_in = filter_{side}_raw >= vec2<i32>(0) & filter_{side}_raw < filter_size;
    {binding}filter_{side} = clamp(filter_{side}_raw, vec2<i32>(0), filter_last);
"
            ),
            Outside::Repeat => format!(
                "    {binding}filter_{side} = ((filter_{side}_raw % filter_size) + filter_size) % filter_size;\n"
            ),
            Outside::Mirror => format!(
                r"    let filter_{side}_folded = ((filter_{side}_raw % (2 * filter_size)) + 2 * filter_size) % (2 * filter_size);
    {binding}filter_{side} = select(filter_{side}_folded, 2 * filter_size - vec2<i32>(1) - filter_{side}_folded, filter_{side}_folded >= filter_size);
"
            ),
        };
    }
    wgsl
}

/// The statements binding the four texels `filter_low_left` to `filter_high_right` a filter mixes,
/// zero where `masked` and `filter_low_in` or `filter_high_in` say it lies past an edge.
fn taps_wgsl(
    texture: &str,
    level: &str,
    masked: bool,
    per_texel: &impl Fn(&str) -> String,
) -> String {
    let mut wgsl = String::new();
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
    for (name, texel, (x, y)) in corners {
        let raw = format!("{name}_raw");
        let texel_wgsl = per_texel(&raw);
        let value = if masked {
            format!("select(vec4<f32>(0.0), {texel_wgsl}, filter_{x}_in.x && filter_{y}_in.y)")
        } else {
            texel_wgsl
        };
        wgsl += &format!(
            "    let {raw} = textureLoad({texture}, {texel}, {level});\n    let {name} = {value};\n"
        );
    }
    wgsl
}
