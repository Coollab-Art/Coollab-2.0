use crate::prelude::*;
use slots::prelude::ImageEncodingValue;

/// `image` in the `target` encoding and, with a `target_size`, at that size,
/// placed and filtered as `fit` says: itself when it already is both
/// (`ImageData::converted_to`, `ImageData::resampled`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertImage {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts. Only without a `target_size`.
    pub also_accepted: Vec<Encoding>,
    /// How an image with alpha loses it, for a `target` without.
    pub alpha_removal: AlphaRemoval,
    /// Set with `fit`.
    pub target_size: Option<InputPin<DtyImageSize>>,
    pub fit: Option<ResizeBehaviour>,
}

impl Execute for OpConvertImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let ImageEncodingValue(target) = ctx.resolve(&self.target)?;
        let key = ctx.output_key(0);
        let converted = match (&self.target_size, self.fit) {
            (Some(target_size), Some(fit)) => {
                let target_size = ctx.resolve(target_size)?.0;
                image.resampled(
                    target_size,
                    fit,
                    &target,
                    self.alpha_removal,
                    key,
                    &mut ctx.frame_context(),
                )?
            }
            (None, None) => {
                if self
                    .also_accepted
                    .iter()
                    .any(|accepted| image.encoding().holds_as(accepted))
                {
                    return Ok(ExecuteOutcome::Ready(vec![Data::Image(image)]));
                }
                image.converted_to(&target, self.alpha_removal, key, &mut ctx.frame_context())?
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(internal_error!(
                    "an image conversion with a target size needs a fit, and only then"
                ));
            }
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Image(converted)]))
    }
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
