use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;

/// The elements of a buffer of any kind - a Table's column - at `indices`,
/// in their order (`BufferData::gathered`): each column of a Table sorted,
/// filtered or paired with another's rows, once the rows are chosen.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpGatherElements {
    pub label: Option<String>,
    pub buffer: UntypedInputPin,
    pub indices: InputPin<DtyBuffer<DtyInteger>>,
}

impl Execute for OpGatherElements {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let indices = ctx.resolve(&self.indices)?;
        let gathered = match ctx.resolve_data(self.buffer.from)? {
            Data::Buffer(buffer) => {
                buffer.gathered(ctx.output_key(0), &indices, &mut ctx.frame_context())?
            }
            other => {
                return Err(internal_error!(
                    "the elements of a {} are gathered, not a buffer's",
                    <&str>::from(&other)
                ));
            }
        };
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(gathered)]))
    }
}

impl OpTraits for OpGatherElements {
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
