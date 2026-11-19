use crate::prelude::*;
use slots::prelude::ImageEncodingValue;

/// `image` in the `target` encoding: itself when it already is
/// (`ImageData::converted_to`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertImageEncoding {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts.
    pub also_accepted: Vec<Encoding>,
}

impl Execute for OpConvertImageEncoding {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let ImageEncodingValue(target) = ctx.resolve(&self.target)?;
        let key = ctx.output_key(0);
        if self
            .also_accepted
            .iter()
            .any(|accepted| image.encoding().holds_as(accepted))
        {
            return Ok(ExecuteOutcome::Ready(vec![Data::Image(image)]));
        }
        let converted = image.converted_to(&target, key, &mut ctx.frame_context())?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(converted)]))
    }
}

impl OpTraits for OpConvertImageEncoding {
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
