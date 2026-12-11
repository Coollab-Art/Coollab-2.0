use crate::operations::gpu::SamplerAddressMode;
use crate::prelude::*;
use glam::DVec4;
use slots::prelude::*;
use slots::{EnumValueBridge, Region2D};

/// How an image spans the scene frame (`OpSetImageSpan`), as a shader reading it as a function of
/// a point takes it: the region it spans, what it is outside it, the address mode a hardware
/// sampler reads it with - clamped where it is transparent outside, which the shader fades out -
/// and the texel it fades to there (`ImageSpan::transparent_texel`).
/// Keyed by what it gives, so what reads it - a sampler, a uniform - keeps its key while an image
/// moving every frame spans the frame alike.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpReadImageSpan {
    pub image: InputPin<DtyAnyImage>,
}

impl Execute for OpReadImageSpan {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let span = image.span();
        let address_mode = match span.outside {
            Outside::Transparent | Outside::Clamp => SamplerAddressMode::Clamp,
            Outside::Mirror => SamplerAddressMode::MirrorRepeat,
            Outside::Repeat => SamplerAddressMode::Repeat,
        };
        let transparent_texel = span.transparent_texel(&image.stored().encoding())?;
        // Order must match the compiler's `ReadImageSpanOutputs` field order.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Region2D(span.region_of(image.size()?)),
            Data::Value(span.outside.to_value()),
            Data::Value(address_mode.to_value()),
            Data::Value(Value::Vector4(Vector4Value(DVec4::from_array(
                transparent_texel.map(f64::from),
            )))),
        ]))
    }
}

impl OpTraits for OpReadImageSpan {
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

/// The corners of `region`, what a shader reads of it.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpRegionCorners {
    pub region: InputPin<DtyRegion2D>,
}

impl Execute for OpRegionCorners {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let Region2D { min, max } = ctx.resolve(&self.region)?;
        // Order must match the compiler's `RegionCornersOutputs` field order.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::Vector2(Vector2Value(min))),
            Data::Value(Value::Vector2(Vector2Value(max))),
        ]))
    }
}

impl OpTraits for OpRegionCorners {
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
