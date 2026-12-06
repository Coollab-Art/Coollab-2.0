//! What part of the scene frame an image spans, and what it is outside it (`ImageSpan`): set by
//! its producer ([`OpSpanImage`]), read by whatever reads the image as a function of a point
//! ([`OpImageSpan`]), and the region a bake covers ([`OpBakeRegion`]).

use crate::operations::gpu::SamplerAddressMode;
use crate::prelude::*;
use slots::prelude::glam::DVec2;
use slots::prelude::*;
use slots::{EnumValueBridge, Outside, Region2D};

/// Pin data-type marker for [`Outside`], which lives in `slots`: what `#[derive(EnumDataType)]`
/// emits beside an enum of this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyOutside;

impl WithDataType for DtyOutside {
    fn data_type() -> DataType {
        DataType::ENUM
    }
}

impl StaticPinKind for DtyOutside {
    type Declaration = NoEncodingChoice;
    fn pin_data_type() -> DataType {
        DataType::ENUM
    }
    fn editable_default() -> Option<(Value, slots::EditingSpec)> {
        Some((Outside::default().to_value(), Outside::editing_spec()))
    }
}

impl TypedValue for Outside {
    type DataType = DtyOutside;
    fn into_value(self) -> Value {
        self.to_value()
    }
}

/// The image, spanning the region from `region_min` to `region_max` - both or neither: the frame
/// of its own size without them - and `outside` it. Its pixels are its input's, under its key.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSpanImage {
    pub image: InputPin<DtyAnyImage>,
    pub outside: InputPin<DtyOutside>,
    pub region_min: Option<InputPin<DtyVector2>>,
    pub region_max: Option<InputPin<DtyVector2>>,
}

impl Execute for OpSpanImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let region = match (&self.region_min, &self.region_max) {
            (Some(min), Some(max)) => Some(Region2D {
                min: ctx.resolve(min)?.0,
                max: ctx.resolve(max)?.0,
            }),
            (None, None) => None,
            (Some(_), None) | (None, Some(_)) => {
                return Err(internal_error!("an image spanning a region of one corner"));
            }
        };
        let span = ImageSpan {
            region,
            outside: ctx.resolve_enum(&self.outside)?,
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            image.with_span(span),
        )]))
    }
}

impl OpTraits for OpSpanImage {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// How an image spans the scene frame, as four outputs a shader reading it as a function of a
/// point takes: the corners of its region, what it is outside it as the number a shader reads
/// (`Outside::shader_index`), and the address mode a hardware sampler reads it with - clamped
/// where it is transparent outside, which the shader fades out.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpImageSpan {
    pub image: InputPin<DtyAnyImage>,
}

impl Execute for OpImageSpan {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let span = image.span();
        let region = span.region_of(image.size()?);
        let address_mode = match span.outside {
            Outside::Transparent | Outside::Clamp => SamplerAddressMode::Clamp,
            Outside::Mirror => SamplerAddressMode::MirrorRepeat,
            Outside::Repeat => SamplerAddressMode::Repeat,
        };
        // Order must match the compiler's `ImageSpanOutputs` field order.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::Vector2(Vector2Value(region.min))),
            Data::Value(Value::Vector2(Vector2Value(region.max))),
            Data::Value(Value::Integer(IntegerValue(
                span.outside.shader_index().into(),
            ))),
            Data::Value(address_mode.into_value()),
        ]))
    }
}

impl OpTraits for OpImageSpan {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

/// The region a bake covers and its size: the frame of `frame_size` grown by each of `growths`,
/// their union - the frame itself without one - at the density `frame_size` gives it
/// (`frame_size`'s height spanning 2 units of the scene frame), capped at the GPU's largest
/// texture with a warning naming `bake`. Warns that each of `reads_anywhere` reads the function
/// baked anywhere, which a bake covering the frame alone gives it only there.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpBakeRegion {
    pub frame_size: InputPin<DtyImageSize>,
    pub growths: Vec<InputPin<DtyNumber>>,
    /// What the bake is of, as its warnings name it.
    pub bake: String,
    /// Each reader of the bake reading it anywhere (`Bounds::Unbounded`), as its warning names it.
    pub reads_anywhere: Vec<String>,
}

impl Execute for OpBakeRegion {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let frame_size = ctx.resolve(&self.frame_size)?.0;
        let growths = (self.growths.iter())
            .map(|growth| Ok(ctx.resolve(growth)?.0))
            .collect::<Result<Vec<_>>>()?;
        let max_texels = ctx.shared.gpu.device.limits().max_texture_dimension_2d;
        let region = BakeRegion::of(frame_size, &growths, max_texels)?;
        let mut warnings: Vec<(String, Box<dyn FnOnce() -> Error>)> = Vec::new();
        if region.is_capped {
            let label = self.bake.clone();
            let size = region.size;
            warnings.push((
                "capped".to_owned(),
                Box::new(move || {
                    user_error!(
                        "{label} is baked at {}x{}, the largest texture this GPU holds, over a region needing more: it is blurred",
                        size.width(),
                        size.height()
                    )
                    .fix("read it over a smaller distance, or at a lower resolution")
                }),
            ));
        }
        for reader in &self.reads_anywhere {
            let label = self.bake.clone();
            let reader = reader.clone();
            warnings.push((
                format!("anywhere {reader}"),
                Box::new(move || {
                    user_error!(
                        "{reader} reads {label} anywhere, but it is baked over the visible frame only: beyond it, it reads its edge"
                    )
                    .fix("wire a function calling no `dpdx`, `fwidth` nor `textureSample`, which is read where it is needed, unbaked")
                }),
            ));
        }
        ctx.warn_while_it_holds(warnings)?;
        // Order must match the compiler's `BakeRegionOutputs` field order.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::ImageSize(ImageSizeValue(region.size))),
            Data::Value(Value::Vector2(Vector2Value(region.region.min))),
            Data::Value(Value::Vector2(Vector2Value(region.region.max))),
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
        keying: Keying::Kind(|_| KeyKind::Pure),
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
    fn of(frame_size: ImageSize, growths: &[f64], max_texels: u32) -> Result<Self> {
        let frame_size_f64 = DVec2::new(frame_size.width().into(), frame_size.height().into());
        let frame = Region2D::frame_of(frame_size_f64);
        let region = match growths {
            [] => frame,
            [first, rest @ ..] => (rest.iter()).fold(frame.dilated(*first), |region, growth| {
                region.union(frame.dilated(*growth))
            }),
        };
        let (width, height) = region.texels_at(frame_size_f64.y / 2.);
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

    fn size(width: u32, height: u32) -> ImageSize {
        ImageSize::new(width, height).unwrap()
    }

    #[test]
    fn with_no_growth_a_bake_covers_its_frame_at_its_size() {
        let bake = BakeRegion::of(size(160, 90), &[], 8192).unwrap();
        assert_eq!(bake.size, size(160, 90));
        assert_eq!(bake.region, Region2D::frame_of(DVec2::new(160., 90.)));
        assert!(!bake.is_capped);
    }

    /// Grown by 0.1 on each side, at 50 texels per unit: 5 more texels on each side.
    #[test]
    fn a_growth_widens_the_bake_at_the_same_density() {
        let bake = BakeRegion::of(size(100, 100), &[0.1], 8192).unwrap();
        assert_eq!(bake.size, size(110, 110));
        assert!((bake.region.max.x - 1.1).abs() < 1e-12);
    }

    #[test]
    fn several_growths_cover_their_union() {
        let bake = BakeRegion::of(size(100, 100), &[0.1, 0.3, -0.2], 8192).unwrap();
        assert_eq!(bake.size, size(130, 130));
    }

    #[test]
    fn a_bake_larger_than_the_largest_texture_is_capped() {
        let bake = BakeRegion::of(size(100, 100), &[100.], 1024).unwrap();
        assert_eq!(bake.size, size(1024, 1024));
        assert!(bake.is_capped);
    }
}
