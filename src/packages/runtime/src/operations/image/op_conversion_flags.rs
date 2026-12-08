use crate::gpu::texel_conversion::TexelConversion;
use crate::prelude::*;
use slots::prelude::*;
use slots::{CodeEncoding, ColorLosses, RadianceToColor, ValueType};

/// The flags converting the texels of `image`, an image whose encoding is known only at runtime,
/// into `to` - in the `ColorSpace` option `space` holds where `to`'s space is known only at runtime -
/// as a shader reading it as a function applies them (`converted_by_flags_wgsl`): per texel, then
/// once filtered, as `filtering` says, as an `IntVector2` the uniform write narrows into a
/// `vec2<i32>` whose bits the shader reads as a `vec2<u32>`. Computed from the image's own
/// `Stored`, so nothing converts it into an encoding chosen in advance.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConversionFlags {
    pub image: InputPin<DtyAnyImage>,
    pub space: Option<InputPin<DtyEnum>>,
    pub to: CodeEncoding,
    pub filtering: FlagsFiltering,
    /// How `Radiance` is shown as a `Color`, where the image holds `Radiance` and `to` is a
    /// `Color`.
    pub radiance_to_color: RadianceToColor,
}

/// Where the shader applying [`OpConversionFlags`] filters the texels it converts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlagsFiltering {
    /// Filtered as they are stored, by a hardware sampler or as a texture is read: every step
    /// applied to the filtered value (`TexelConversion::between`).
    AsStored,
    /// Filtered by hand, each texel converted first into what it is filtered in
    /// (`TexelConversion::through_filtering`).
    ByHand,
}

impl Execute for OpConversionFlags {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let space = (self.space.as_ref())
            .map(|space| ctx.resolve(space))
            .transpose()?
            .and_then(|space| space.as_int());
        let flags = conversion_flags(
            &image.stored().encoding(),
            &self.to,
            space,
            self.filtering,
            self.radiance_to_color,
        )?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::IntVector2(
            IntVector2Value(glam::I64Vec2::new(
                i64::from(i32::from_ne_bytes(flags[0].to_ne_bytes())),
                i64::from(i32::from_ne_bytes(flags[1].to_ne_bytes())),
            )),
        ))]))
    }
}

/// [`OpConversionFlags`]'s flags of a texel encoded as `from` converted into `to`, in the
/// `ColorSpace` option numbered `space` where its space is known only at runtime.
fn conversion_flags(
    from: &Encoding,
    to: &CodeEncoding,
    space: Option<i64>,
    filtering: FlagsFiltering,
    radiance_to_color: RadianceToColor,
) -> Result<[u32; 2]> {
    let to_encoding = match to {
        CodeEncoding::Fixed(encoding) => *encoding,
        CodeEncoding::ColorSpaceAtRuntime { .. } => space
            .and_then(|space| to.in_option(space))
            .with_internal_context(|| format!("converting into the space of option {space:?}"))?,
    };
    let losses = ColorLosses {
        radiance: (from.value_type() == ValueType::Radiance
            && to_encoding.value_type() == ValueType::Color)
            .then_some(radiance_to_color),
        ..ColorLosses::default()
    };
    let conversion = match filtering {
        FlagsFiltering::AsStored => TexelConversion::between(from, &to_encoding, losses)?,
        FlagsFiltering::ByHand => TexelConversion::through_filtering(from, &to_encoding, losses)?,
    };
    conversion.flags_for_a_value()
}

impl OpTraits for OpConversionFlags {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        // Keyed by what it gives, as `OpReadImageSpan`: what reads it keeps its key while the
        // image changes every frame in one encoding.
        keying: Keying::Kind(|_| KeyKind::Output),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{AlphaEncoding, ColorRange, ColorSpace};

    /// An image already in the space read in converts nothing; one in another converts.
    #[test]
    fn flags_follow_the_space_the_input_holds() {
        let to = CodeEncoding::ColorSpaceAtRuntime {
            alpha: AlphaEncoding::Premultiplied,
        };
        let oklab = Encoding::color(ColorSpace::Oklab, AlphaEncoding::Premultiplied);
        let number_of = |encoding: &Encoding| {
            to.possible_encodings()
                .iter()
                .position(|possible| possible == encoding)
                .unwrap() as i64
        };
        let in_oklab = conversion_flags(
            &oklab,
            &to,
            Some(number_of(&oklab)),
            FlagsFiltering::AsStored,
            RadianceToColor::default(),
        )
        .unwrap();
        assert_eq!(in_oklab, [0, 0], "read in the space it is stored in");
        let linear = Encoding::color(
            ColorSpace::LinearSrgb {
                range: ColorRange::Overshoot,
            },
            AlphaEncoding::Premultiplied,
        );
        let in_linear = conversion_flags(
            &oklab,
            &to,
            Some(number_of(&linear)),
            FlagsFiltering::AsStored,
            RadianceToColor::default(),
        )
        .unwrap();
        assert_ne!(in_linear, [0, 0]);
        assert!(
            conversion_flags(
                &oklab,
                &to,
                None,
                FlagsFiltering::AsStored,
                RadianceToColor::default()
            )
            .is_err(),
            "a space known only at runtime, but read from nothing"
        );
    }
}
