use crate::prelude::*;
use slots::prelude::{ImageEncodingValue, Value};

/// The join of its `Color` images' encodings (`Encoding::join`), keyed by
/// the encoding it gives (`KeyKind::Output`): what reads it runs again only
/// when the join changes, not each time its images do. See
/// `294-Declared Image Kinds and the Encoding Join.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpJoinImageEncodings {
    pub images: Vec<InputPin<DtyColorImage>>,
}

impl Execute for OpJoinImageEncodings {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let encodings = (self.images.iter())
            .map(|image| Ok(*ctx.resolve(image)?.encoding()))
            .collect::<Result<Vec<_>>>()?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(
            Value::ImageEncoding(ImageEncodingValue(Encoding::join(encodings)?)),
        )]))
    }
}

impl OpTraits for OpJoinImageEncodings {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyImageEncoding::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Output),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
