use crate::prelude::*;
use slots::prelude::{ImageEncodingValue, Value};

/// The join of its `Color` images' encodings (`Encoding::join`): what a pass
/// rendering from all of them renders into, where they are known only at
/// runtime (`TargetFormat::OfEncoding`, `EncodingSource::FromPin`). Keyed by
/// its images, so it runs with them; only its value tells whether the
/// encoding changed.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpJoinImageEncodings {
    pub images: Vec<InputPin<DtyAnyImage>>,
}

impl Execute for OpJoinImageEncodings {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let mut encodings = Vec::with_capacity(self.images.len());
        for image in &self.images {
            encodings.push(*ctx.resolve(image)?.encoding());
        }
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::ImageEncoding(
            ImageEncodingValue(Encoding::join(&encodings)?),
        ))]))
    }
}

impl OpTraits for OpJoinImageEncodings {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
