use crate::audio::MultiChannelBufferData;
use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// Calls `body` once per channel of its multi-channel audio input: a
/// function from a channel's buffer, its one `GraphInput`, to a buffer or a
/// Float value (one sample). See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpPerChannel {
    pub label: Option<String>,
    pub audio: InputPin<DtyMultiChannelBuffer>,
    pub body: FunctionId,
}

impl OpPerChannel {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

impl Execute for OpPerChannel {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("PerChannel")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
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
            let CallOutcome::Output(output) = ctx.call(index, self.body, &[argument])? else {
                return Ok(OpOutput::Pending);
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

        Ok(OpOutput::Ready(vec![Data::MultiChannelBuffer(
            MultiChannelBufferData::new(result_channels),
        )]))
    }
}
