use crate::prelude::*;
use slots::prelude::*;
use slots::{Region2D, pixels_per_scene_unit, size_in_pixels};

/// The region a bake covers and its size: the frame of `frame_size` grown by each of `dilations`,
/// the union of the frame and of each - the frame itself without one - at the density
/// `frame_size` gives it, capped at the GPU's largest texture with a warning naming the bake (its
/// label). Keyed by what it gives, so the bake keeps its key while its region stays the same.
/// See `328-Regions.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpBakeRegion {
    pub frame_size: InputPin<DtyImageSize>,
    pub dilations: Vec<InputPin<DtyNumber>>,
}

impl Execute for OpBakeRegion {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let frame_size = ctx.resolve(&self.frame_size)?.0;
        let dilations = (self.dilations.iter())
            .map(|dilation| Ok(ctx.resolve(dilation)?.0))
            .collect::<Result<Vec<_>>>()?;
        let max_texels = ctx.shared.gpu.device.limits().max_texture_dimension_2d;
        let region = BakeRegion::of(frame_size, &dilations, max_texels)?;
        let capped = if region.is_capped {
            let label = ctx.op_label()?.to_owned();
            let size = region.size;
            Some(("capped", move || {
                user_error!(
                    "{label} is baked at {}x{}, the largest texture this GPU holds, over a region needing more: it is blurred",
                    size.width(),
                    size.height()
                )
                .fix("read it over a smaller distance, or at a lower resolution")
            }))
        } else {
            None
        };
        ctx.warn_while_it_holds(capped)?;
        // Order must match the compiler's `BakeRegionOutputs` field order.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::ImageSize(ImageSizeValue(region.size))),
            Data::Region2D(region.region),
        ]))
    }
}

impl OpTraits for OpBakeRegion {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Output),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// What [`OpBakeRegion`] computes.
#[derive(Debug, PartialEq)]
struct BakeRegion {
    region: Region2D,
    size: ImageSize,
    /// Whether its size was capped at the largest texture.
    is_capped: bool,
}

impl BakeRegion {
    fn of(frame_size: ImageSize, dilations: &[f64], max_texels: u32) -> Result<Self> {
        let frame_size = size_in_pixels(frame_size);
        let frame = Region2D::frame_of(frame_size);
        // From the frame itself: a negative dilation never shrinks the bake below what is shown.
        let region = (dilations.iter())
            .map(|by| frame.dilated(*by))
            .fold(frame, Region2D::union);
        let (width, height) = region.texels_at(pixels_per_scene_unit(frame_size));
        // TODO(Compiler) a size near the device's maximum is more likely to fail to allocate than
        // to be capped: cap at a budget instead, once measured.
        let capped = |texels: u64| u32::try_from(texels).unwrap_or(u32::MAX).min(max_texels);
        let size = ImageSize::new(capped(width), capped(height))?;
        Ok(Self {
            region,
            is_capped: u64::from(size.width()) < width || u64::from(size.height()) < height,
            size,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::prelude::glam::DVec2;

    fn size(width: u32, height: u32) -> ImageSize {
        ImageSize::new(width, height).unwrap()
    }

    #[test]
    fn with_no_dilation_a_bake_covers_its_frame_at_its_size() {
        let bake = BakeRegion::of(size(160, 90), &[], 8192).unwrap();
        assert_eq!(bake.size, size(160, 90));
        assert_eq!(bake.region, Region2D::frame_of(DVec2::new(160., 90.)));
        assert!(!bake.is_capped);
    }

    /// Grown by 0.1 on each side, at 50 texels per unit: 5 more texels on each side.
    #[test]
    fn a_dilation_widens_the_bake_at_the_same_density() {
        let bake = BakeRegion::of(size(100, 100), &[0.1], 8192).unwrap();
        assert_eq!(bake.size, size(110, 110));
        assert!((bake.region.max.x - 1.1).abs() < 1e-12);
    }

    #[test]
    fn several_dilations_cover_their_union() {
        let bake = BakeRegion::of(size(100, 100), &[0.1, 0.3, -0.2], 8192).unwrap();
        assert_eq!(bake.size, size(130, 130));
    }

    /// A reader reading closer than its points still reads what is shown.
    #[test]
    fn a_negative_dilation_still_covers_the_frame() {
        let bake = BakeRegion::of(size(100, 100), &[-0.2], 8192).unwrap();
        assert_eq!(bake.size, size(100, 100));
        assert_eq!(bake.region, Region2D::frame_of(DVec2::new(100., 100.)));
    }

    #[test]
    fn a_bake_larger_than_the_largest_texture_is_capped() {
        let bake = BakeRegion::of(size(100, 100), &[100.], 1024).unwrap();
        assert_eq!(bake.size, size(1024, 1024));
        assert!(bake.is_capped);
    }
}
