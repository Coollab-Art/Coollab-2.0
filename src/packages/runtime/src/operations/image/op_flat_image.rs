use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// A `size`-sized image of one `value`, stored in `encoding`, which is of the
/// value's kind: a constant texture of a direction or of numbers
/// (`ImageData::flat`). A flat colour is `OpFlatColorImage`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFlatImage {
    pub label: Option<String>,
    pub value: UntypedInputPin,
    pub size: InputPin<DtyImageSize>,
    pub encoding: Encoding,
}

impl Execute for OpFlatImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let value = ctx.resolve_value(self.value.from)?;
        let size = ctx.resolve(&self.size)?.0;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(ImageData::flat(
            ctx.output_key(0),
            &value,
            self.encoding,
            size,
        )?)]))
    }
}

impl OpTraits for OpFlatImage {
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
