use crate::prelude::*;
use slots::prelude::ColorValue;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpColorAttachment {
    pub image: InputPin<DtyAnyImage>,
    pub clear_color: Option<InputPin<DtyColor>>,
}

impl Execute for OpColorAttachment {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let load = match &self.clear_color {
            Some(clear_color) => {
                let [r, g, b, a] = cleared_to(ctx.resolve(clear_color)?, image.encoding())?;
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: r as f64,
                    g: g as f64,
                    b: b as f64,
                    a: a as f64,
                })
            }
            // No clear-color pin: load what is there.
            None => wgpu::LoadOp::Load,
        };
        let ops = wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        };

        Ok(ExecuteOutcome::Ready(vec![Data::ColorAttachment(
            ColorAttachmentData { image, ops },
        )]))
    }
}

/// The texel `color` is written as into an image of `encoding`: converted
/// into it, as a value and an image are, for a colour or `Radiance`. An image
/// of another ValueType (a G-buffer's normals, its positions) holds no colour, and
/// is cleared to the channels as they are.
fn cleared_to(color: ColorValue, encoding: &Encoding) -> Result<[f32; 4]> {
    if !encoding.value_type().is_color() {
        return Ok(color.channels());
    }
    EncodingConversion::between(&ColorValue::ENCODING, encoding)?
        .applied_to_channels(color.channels())
}

impl OpTraits for OpColorAttachment {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyColorAttachment::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A half-transparent sRGB grey clears a linear premultiplied image to
    /// its light, scaled by its alpha.
    #[test]
    fn a_clear_colour_is_converted_into_its_attachments_encoding() {
        let linear_premultiplied = Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F16, ColorRange::InRange),
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Premultiplied,
        };
        let [r, g, b, a] =
            cleared_to(ColorValue::new(0.5, 0.5, 0.5, 0.5), &linear_premultiplied).unwrap();
        let linear_half = ColorSpace::Srgb.channel_to_linear(0.5);
        for channel in [r, g, b] {
            assert!((channel - linear_half * 0.5).abs() < 1e-4, "{channel}");
        }
        assert_eq!(a, 0.5);
    }

    #[test]
    fn a_clear_colour_is_written_as_it_is_in_its_own_encoding() {
        let color = ColorValue::new(0.25, 0.5, 0.75, 1.);
        assert_eq!(
            cleared_to(color, &ColorValue::ENCODING).unwrap(),
            color.channels()
        );
    }
}
