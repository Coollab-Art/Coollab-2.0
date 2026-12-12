use crate::operations::gpu::stored_from_pin;
use crate::operations::image::op_convert_image::warn_of_a_runtime_clamp;
use crate::prelude::*;
use slots::{AcceptedAsItIs, ColorLosses, Stored};

/// The image with its mip chain, for a pass that reads it above level 0: no other texture has
/// one. The chain is built in the storage `conversion` gives, level 0 converted into it, or in
/// the image's own, each smaller level filtered as its type wants (`ImageData::mipmapped`).
/// See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMipmapped {
    pub image: InputPin<DtyAnyImage>,
    /// `None` for a chain built in the image's own storage: a reader taking it as it is, its
    /// texels converted by flags read at runtime.
    #[input_pins]
    pub conversion: Option<MipConversion>,
    /// Who to warn when it clamps a `Color` past 1 into its target, as
    /// `OpConvertImage::runtime_clamp_warning`.
    #[input_pins]
    pub runtime_clamp_warning: Option<ClampedReading>,
}

/// The storage a chain is built in, its image converted on the way (`OpMipmapped::conversion`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct MipConversion {
    pub target: InputPin<DtyImageStorage>,
    /// What else its reader accepts as it is: an image already so keeps its own encoding, its
    /// chain built in it.
    pub also_accepted: Option<AcceptedAsItIs>,
    /// How an image loses what `target` can't hold: its alpha, its
    /// `Radiance` shown as a `Color`.
    pub losses: ColorLosses,
}

impl MipConversion {
    fn accepts_as_it_is(&self, stored: &Stored) -> bool {
        (self.also_accepted.as_ref()).is_some_and(|accepted| accepted.accepts(stored))
    }
}

impl Execute for OpMipmapped {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let (target, losses) = match &self.conversion {
            Some(conversion) if conversion.accepts_as_it_is(image.stored()) => {
                (*image.stored(), conversion.losses)
            }
            Some(conversion) => (stored_from_pin(&conversion.target, ctx)?, conversion.losses),
            None => (*image.stored(), ColorLosses::default()),
        };
        let key = ctx.output_key(0);
        let mipmapped = image.mipmapped(key, &target, losses, &mut ctx.frame_context())?;
        warn_of_a_runtime_clamp(ctx, self.runtime_clamp_warning.as_ref(), mipmapped.clamp)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(mipmapped.image)]))
    }
}

impl OpTraits for OpMipmapped {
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
