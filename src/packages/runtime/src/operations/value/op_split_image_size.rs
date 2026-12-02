use crate::prelude::*;
use slots::prelude::*;

/// An image size's width and height, as two outputs.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSplitImageSize {
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpSplitImageSize {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        // Order must match the compiler's `SplitImageSizeOutputs` field order -
        // the one link the `StaticOutputs` derive cannot make, since `runtime`
        // can't see that struct.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::Integer(IntegerValue(size.width().into()))),
            Data::Value(Value::Integer(IntegerValue(size.height().into()))),
        ]))
    }
}

impl OpTraits for OpSplitImageSize {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        output_types: || Some(vec![DtyInteger::data_type(), DtyInteger::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
