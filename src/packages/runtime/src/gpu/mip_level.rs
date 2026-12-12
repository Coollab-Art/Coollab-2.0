//! The one rule for the level a reader shrinking an image reads, alone: the finest at most twice
//! as fine as the footprint of what it renders, so a shrunk image neither shimmers, as a finer
//! level would, nor blurs, as one blended with the next coarser does. Written once for the
//! shaders and once for the CPU, which must agree on when a level above the base is read
//! (`356-Root Read Over the Frame.md`).

/// A WGSL `f32` expression of the level of `texture` read where one texel of what is rendered
/// covers `footprint_in_texels` of its base level per axis, clamped to its levels.
/// `footprint_in_texels` names a `vec2<f32>`, read twice.
pub fn mip_level_wgsl(texture: &str, footprint_in_texels: &str) -> String {
    format!(
        "clamp(floor(log2(max({footprint_in_texels}.x, {footprint_in_texels}.y))), 0.0, f32(textureNumLevels({texture}) - 1u))"
    )
}

/// [`mip_level_wgsl`] before it is clamped to the levels a texture has: at least 1 where the
/// reader reads a level above the base, which must then exist.
pub fn unclamped_mip_level(footprint_in_texels: (f32, f32)) -> f32 {
    footprint_in_texels
        .0
        .max(footprint_in_texels.1)
        .log2()
        .floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A level above the base is read from a shrink to half, never before it.
    #[test]
    fn a_coarser_level_is_read_from_a_shrink_to_half() {
        assert_eq!(unclamped_mip_level((1.99, 1.0)), 0.0);
        assert_eq!(unclamped_mip_level((1.0, 2.0)), 1.0);
        assert_eq!(unclamped_mip_level((3.99, 0.5)), 1.0);
        assert!(unclamped_mip_level((0.5, 0.5)) < 0.0);
    }
}
