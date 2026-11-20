use crate::prelude::*;
use slots::prelude::ImageEncodingValue;
use slots::{Accepts, BoundReading};

/// `image` in the `target` encoding and, `fitted`, at its size, placed and
/// filtered as it says: itself when it already is both
/// (`ImageData::converted_to`, `ImageData::resampled`). A wire's conversion
/// is applied per pixel in the same blit: its alpha step is `alpha_removal`,
/// then `reading`, read with the image's own encoding, since an image's
/// kind is only known at runtime (`ImageData::read_as`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertImage {
    pub label: Option<String>,
    pub image: InputPin<DtyAnyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts. Only when not `fitted`, and reading nothing at runtime.
    pub also_accepted: Vec<Encoding>,
    /// How an image with alpha loses it, for a `target` without.
    pub alpha_removal: AlphaRemoval,
    pub reading: BoundReading,
    #[input_pins]
    pub fitted: Option<FitTo>,
}

/// The size an image is fitted to, and how.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct FitTo {
    pub target_size: InputPin<DtyImageSize>,
    pub behaviour: ResizeBehaviour,
}

impl Execute for OpConvertImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let ImageEncodingValue(target) = ctx.resolve(&self.target)?;
        let target = target_of_its_kind(image.encoding(), target, &self.also_accepted);
        let key = ctx.output_key(0);
        let fitted = match &self.fitted {
            Some(fitted) => Some((ctx.resolve(&fitted.target_size)?.0, fitted.behaviour)),
            None => None,
        };
        let reading = TexelReading::new(&self.reading, image.encoding(), &target)?;
        let converted = if reading != TexelReading::default() {
            image.read_as(
                &target,
                self.alpha_removal,
                reading,
                fitted,
                key,
                &mut ctx.frame_context(),
            )?
        } else {
            match fitted {
                Some((target_size, behaviour)) => image.resampled(
                    target_size,
                    behaviour,
                    &target,
                    self.alpha_removal,
                    key,
                    &mut ctx.frame_context(),
                )?,
                None => {
                    if self
                        .also_accepted
                        .iter()
                        .any(|accepted| image.encoding().holds_as(accepted))
                    {
                        return Ok(ExecuteOutcome::Ready(vec![Data::Image(image)]));
                    }
                    image.converted_to(
                        &target,
                        self.alpha_removal,
                        key,
                        &mut ctx.frame_context(),
                    )?
                }
            }
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Image(converted)]))
    }
}

/// `target`, or the best of `target` and `also_accepted` of the kind of an
/// image `encoded` so, when `target` is a colour of the other kind: an image
/// declared `Radiance` may hold a `Color` (`Color < Radiance` plugs as it
/// is), for which the compiler listed both kinds' encodings, and a `Color`
/// must not be made `Radiance`, which a display tonemaps.
// TODO(Color) needless once an image holds the kind it is declared: the image
// Output UiNode declares `Radiance` whatever is wired into it, so a placed
// graph scene outputs as `Radiance` the `Color` its ISF made.
pub(crate) fn target_of_its_kind(
    encoded: &Encoding,
    target: Encoding,
    also_accepted: &[Encoding],
) -> Encoding {
    if target.kind() == encoded.kind() || also_accepted.is_empty() {
        return target;
    }
    let candidates: Vec<Encoding> = std::iter::once(target)
        .chain(also_accepted.iter().copied())
        .collect();
    Accepts::best_target_of_its_kind(&candidates, encoded).unwrap_or(target)
}

impl OpTraits for OpConvertImage {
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
