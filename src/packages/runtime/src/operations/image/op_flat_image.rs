use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// A `size`-sized image of one `value`, stored as `stored`, which is of the
/// value's ValueType: a constant texture of a direction or of numbers
/// (`ImageData::flat`). A flat colour is `OpFlatColorImage`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFlatImage {
    pub value: UntypedInputPin,
    pub size: InputPin<DtyImageSize>,
    pub stored: Stored,
}

impl Execute for OpFlatImage {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let value = ctx.resolve_value(self.value.from)?;
        let size = ctx.resolve(&self.size)?.0;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(ImageData::flat(
            ctx.output_key(0),
            &value,
            self.stored,
            size,
            ImageSpan::default(),
        )?)]))
    }
}

impl OpTraits for OpFlatImage {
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
