use super::op_convert_image::target_of_its_kind;
use crate::prelude::*;
use slots::ColorLosses;
use slots::prelude::ImageEncodingValue;

/// The image in the `target` encoding with its mip chain, for a pass that
/// reads it above level 0: no other texture has one. Level 0 is converted
/// into `target`, and each smaller level filtered as its type wants, then
/// stored in `target` (`ImageData::mipmapped`).
/// See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyAnyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else its reader accepts: an image already in one of them keeps
    /// its own encoding, its chain built in it.
    pub also_accepted: Vec<Encoding>,
    /// How an image loses what `target` can't hold: its alpha, its
    /// `Radiance` shown as a `Color`.
    pub losses: ColorLosses,
}

impl Execute for OpMipmapped {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let ImageEncodingValue(target) = ctx.resolve(&self.target)?;
        let target = if self
            .also_accepted
            .iter()
            .any(|accepted| image.encoding().holds_as(accepted))
        {
            *image.encoding()
        } else {
            target_of_its_kind(image.encoding(), target, &self.also_accepted)
        };
        let key = ctx.output_key(0);
        let mipmapped = image.mipmapped(key, &target, self.losses, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(mipmapped)]))
    }
}

impl OpTraits for OpMipmapped {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
