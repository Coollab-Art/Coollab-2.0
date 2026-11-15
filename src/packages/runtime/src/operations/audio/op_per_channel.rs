use crate::audio::MultiChannelBufferData;
use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// Calls `body` once per channel of its multi-channel audio input: a
/// function from a channel's buffer, its one `GraphInput`, to a buffer or a
/// Float value (one sample). See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPerChannel {
    pub label: Option<String>,
    pub audio: InputPin<DtyMultiChannelBuffer>,
    pub body: FunctionId,
}

impl Execute for OpPerChannel {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let audio_key = ctx.input_key(self.audio.from)?;
        let channels = ctx.resolve(&self.audio)?.into_channels();

        let mut result_channels: Vec<Arc<Vec<f32>>> = Vec::with_capacity(channels.len());
        for (index, channel) in channels.into_iter().enumerate() {
            // Keyed per channel, so the body's ops run for each,
            // and called per channel, so each keeps its own state.
            let argument = KeyedData {
                key: Key::of(&(audio_key, index)),
                data: Data::Buffer(channel),
            };
            let CallOutcome::Output(output) = ctx.call(index, &[argument])? else {
                return Ok(ExecuteOutcome::Pending);
            };
            match output.data {
                Data::Buffer(buffer) => result_channels.push(buffer),
                Data::Value(Value::Float(FloatValue(value))) => {
                    result_channels.push(Arc::new(vec![value as f32]))
                }
                _ => {
                    return Err(internal_error!(
                        "PerChannel: its body must return a Buffer or a Float value"
                    ));
                }
            }
        }

        Ok(ExecuteOutcome::Ready(vec![Data::MultiChannelBuffer(
            MultiChannelBufferData::new(result_channels)?,
        )]))
    }
}

impl OpTraits for OpPerChannel {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: false,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        // Called at the slot of each channel.
        call_slots: |op, _| Ok(CallSlots::Repeated(op.body)),
        // How many channels it calls for is known once the buffer is.
        predicted_calls: |_, _, _| Ok(PredictedCalls::Unknown),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
