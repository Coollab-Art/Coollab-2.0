use crate::operations::gpu::stored_from_pin;
use crate::operations::image::op_convert_image::warn_of_a_runtime_clamp;
use crate::prelude::*;
use slots::{AcceptedAsItIs, ColorLosses};

/// The image in the `target` encoding with its mip chain, for a pass that
/// reads it above level 0: no other texture has one. Level 0 is converted
/// into `target`, and each smaller level filtered as its type wants, then
/// stored in `target` (`ImageData::mipmapped`).
/// See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMipmapped {
    pub image: InputPin<DtyAnyImage>,
    /// `None` for the image's own storage: a reader taking it as it is, its texels converted
    /// by flags read at runtime.
    pub target: Option<InputPin<DtyImageStorage>>,
    /// What else its reader accepts as it is: an image already so keeps its own encoding, its
    /// chain built in it.
    pub also_accepted: Option<AcceptedAsItIs>,
    /// How an image loses what `target` can't hold: its alpha, its
    /// `Radiance` shown as a `Color`.
    pub losses: ColorLosses,
    /// Who to warn when it clamps a `Color` past 1 into `target`, as
    /// `OpConvertImage::runtime_clamp_warning`.
    #[input_pins]
    pub runtime_clamp_warning: Option<ClampedReading>,
}

impl Execute for OpMipmapped {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let target = match &self.target {
            Some(target)
                if !(self.also_accepted.as_ref())
                    .is_some_and(|accepted| accepted.accepts(image.stored())) =>
            {
                stored_from_pin(target, ctx)?
            }
            Some(_) | None => *image.stored(),
        };
        let key = ctx.output_key(0);
        let mipmapped = image.mipmapped(key, &target, self.losses, &mut ctx.frame_context())?;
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
