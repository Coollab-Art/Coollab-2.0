use crate::prelude::*;
use slots::prelude::ImageEncodingValue;

/// `image` in the `target` encoding: itself when it already is, otherwise
/// copied into a texture of that encoding, converted on the way
/// (`ColorConversion`). What the compiler inserts where an image arrives in
/// an encoding its reader does not accept.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertImageEncoding {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    /// A constant, or what a caller asks at each render (a root's
    /// `InheritedRole::OutputEncoding`).
    pub target: InputPin<DtyImageEncoding>,
}

impl Execute for OpConvertImageEncoding {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let ImageEncodingValue(target) = ctx.resolve(&self.target)?;
        let key = ctx.output_key(0);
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
