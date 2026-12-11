//! What part of the scene frame an image spans, and what it is outside it (`ImageSpan`): set by
//! its producer ([`OpSetImageSpan`]), read by whatever reads the image as a function of a point
//! (`OpReadImageSpan`). See `328-Regions.md`.

use crate::prelude::*;
use slots::Backdrop;

/// The image, spanning `region` - the frame of its own size without one - and `outside` it, over
/// `backdrop` where it is transparent there (`ImageSpan::backdrop`). Its pixels are its input's,
/// under its key.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSetImageSpan {
    pub image: InputPin<DtyAnyImage>,
    pub outside: InputPin<DtyOutside>,
    pub region: Option<InputPin<DtyRegion2D>>,
    pub backdrop: Option<Backdrop>,
}

impl Execute for OpSetImageSpan {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let span = ImageSpan {
            region: (self.region.as_ref())
                .map(|region| ctx.resolve(region))
                .transpose()?,
            outside: ctx.resolve_enum(&self.outside)?,
            backdrop: self.backdrop,
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Image(
            image.with_span(span),
        )]))
    }
}

impl OpTraits for OpSetImageSpan {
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
