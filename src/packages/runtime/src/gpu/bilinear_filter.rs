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

impl FilterOutside<'_> {
    /// Whether the filter may read a texel past an edge as zero, which only
    /// `Outside::Transparent` does.
    fn zeroes_past_edges(self) -> bool {
        match self {
            FilterOutside::Fixed(outside) => outside == Outside::Transparent,
            FilterOutside::Read { .. } => true,
        }
    }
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
    let filter_low_raw = vec2<i32>(filter_base);
    let filter_high_raw = filter_low_raw + vec2<i32>(1);
    var filter_low: vec2<i32>;
    var filter_high: vec2<i32>;
"
    );
    let zeroes_past_edges = outside.zeroes_past_edges();
    if zeroes_past_edges {
        wgsl += "    var filter_low_in = vec2<bool>(true);\n    var filter_high_in = vec2<bool>(true);\n";
    }
    // Only the texels' coordinates, and whether they lie past an edge, depend on `outside`: the
    // texels are loaded and passed through `per_texel` once, after, since DXC inlines every call
    // and WARP's shader compiler chokes on a shader holding a copy per option (`guidelines/glsl.md`).
    wgsl += &match outside {
        FilterOutside::Fixed(outside) => coordinates_wgsl(outside),
        FilterOutside::Read { position, constant } => read_coordinates_wgsl(position, constant),
    };
    wgsl += &taps_wgsl(texture, level, zeroes_past_edges, &per_texel);
    wgsl += "    let filtered = mix(mix(filter_low_left, filter_low_right, filter_blend.x), mix(filter_high_left, filter_high_right, filter_blend.x), filter_blend.y);\n";
    wgsl
}

/// The row and column of texels at or before `filter_at`, and the ones after it.
const SIDES: [&str; 2] = ["low", "high"];

/// A switch running the [`coordinates_wgsl`] of the option the WGSL `position` picks, the last
/// option also the default.
fn read_coordinates_wgsl(position: &str, constant: &dyn Fn(Outside) -> String) -> String {
    let mut wgsl = format!("    switch {position} {{\n");
    let options = Outside::variants();
    for (index, option) in options.iter().enumerate() {
        let default = if index + 1 == options.len() {
            ", default"
        } else {
            ""
        };
        wgsl += &format!(
            "    case {}{default}: {{\n{}    }}\n",
            constant(*option),
            coordinates_wgsl(*option)
        );
    }
    wgsl + "    }\n"
}

/// The statements assigning `filter_low` and `filter_high` the coordinates loaded for
/// `filter_low_raw` and `filter_high_raw`, brought back inside the texture as `outside` says. For
/// `Outside::Transparent`, they also assign `filter_low_in` and `filter_high_in`, whether the raw
/// ones lie inside.
fn coordinates_wgsl(outside: Outside) -> String {
    let clamped = |side: &str| {
        format!("    filter_{side} = clamp(filter_{side}_raw, vec2<i32>(0), filter_last);\n")
    };
    let mut wgsl = match outside {
        Outside::Mirror => "    let filter_period = 2 * filter_size;\n".to_owned(),
        Outside::Clamp | Outside::Transparent | Outside::Repeat => String::new(),
    };
    for side in SIDES {
        wgsl += &match outside {
            Outside::Clamp => clamped(side),
            Outside::Transparent => format!(
                "    filter_{side}_in = filter_{side}_raw >= vec2<i32>(0) & filter_{side}_raw < filter_size;\n{}",
                clamped(side)
            ),
            Outside::Repeat => format!(
                "    filter_{side} = ((filter_{side}_raw % filter_size) + filter_size) % filter_size;\n"
            ),
            Outside::Mirror => format!(
                r"    let filter_{side}_folded = ((filter_{side}_raw % filter_period) + filter_period) % filter_period;
    filter_{side} = select(filter_{side}_folded, filter_period - vec2<i32>(1) - filter_{side}_folded, filter_{side}_folded >= filter_size);
"
            ),
        };
    }
    wgsl
}

/// The statements binding the four texels `filter_low_left` to `filter_high_right` a filter mixes,
/// zero where `zeroes_past_edges` and `filter_low_in` or `filter_high_in` say it lies past an edge.
fn taps_wgsl(
    texture: &str,
    level: &str,
    zeroes_past_edges: bool,
    per_texel: &impl Fn(&str) -> String,
) -> String {
    let mut wgsl = String::new();
    for y in SIDES {
        for (x, column) in [("low", "left"), ("high", "right")] {
            let name = format!("filter_{y}_{column}");
            let raw = format!("{name}_raw");
            let texel_wgsl = per_texel(&raw);
            let value = if zeroes_past_edges {
                format!("select(vec4<f32>(0.0), {texel_wgsl}, filter_{x}_in.x && filter_{y}_in.y)")
            } else {
                texel_wgsl
            };
            wgsl += &format!(
                "    let {raw} = textureLoad({texture}, vec2<i32>(filter_{x}.x, filter_{y}.y), {level});\n    let {name} = {value};\n"
            );
        }
    }
    wgsl
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Every way of reading past the edges, each filter wrapped in a function naga must accept.
    fn every_outside(test: impl Fn(FilterOutside)) {
        let constant = |option: Outside| format!("OUTSIDE_{}", option.label().to_uppercase());
        for option in Outside::variants() {
            test(FilterOutside::Fixed(*option));
        }
        test(FilterOutside::Read {
            position: "outside",
            constant: &constant,
        });
    }

    #[test]
    fn its_wgsl_compiles_for_every_outside() {
        every_outside(|outside| {
            let constants: String = (Outside::variants().iter().enumerate())
                .map(|(index, option)| {
                    format!(
                        "const OUTSIDE_{}: i32 = {index};\n",
                        option.label().to_uppercase()
                    )
                })
                .collect();
            let body = bilinear_filter_wgsl("source", "uv", "0", outside, |texel| {
                format!("vec4<f32>({texel})")
            });
            let wgsl = format!(
                "{constants}@group(0) @binding(0) var source: texture_2d<f32>;\nfn filtered_at(uv: vec2<f32>, outside: i32) -> vec4<f32> {{\n{body}    return filtered;\n}}\n"
            );
            if let Err(error) = wgpu::naga::front::wgsl::parse_str(&wgsl) {
                panic!("{}\n{wgsl}", error.emit_to_string(&wgsl));
            }
        });
    }

    /// One conversion per texel whatever `outside` is: a copy per option made shaders too big for
    /// WARP's shader compiler.
    #[test]
    fn each_texel_is_converted_once() {
        every_outside(|outside| {
            let calls = Cell::new(0);
            bilinear_filter_wgsl("source", "uv", "0", outside, |texel| {
                calls.set(calls.get() + 1);
                texel.to_owned()
            });
            assert_eq!(calls.get(), 4);
        });
    }
}
