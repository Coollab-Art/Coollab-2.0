use crate::audio::MultiChannelBufferData;
use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// Calls `inner` once per channel of its multi-channel audio input: a
/// function `Buffer -> Buffer` (or a Float value), its one `GraphInput` fed
/// the channel buffer. See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpPerChannelDesc {
    pub label: Option<String>,
    pub audio: InputPin<DtyMultiChannelBuffer>,
    pub inner: FunctionId,
}

impl OpPerChannelDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

pub type OpPerChannel = OpPerChannelDesc;

impl Operation for OpPerChannel {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("PerChannel")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let audio_key = ctx.input_key(self.audio.from)?;
        let channels = ctx.resolve(&self.audio)?.into_channels();

        let mut result_channels: Vec<Arc<Vec<f32>>> = Vec::with_capacity(channels.len());
        for (index, channel) in channels.into_iter().enumerate() {
            // Keyed per channel, so the inner function's ops run for each,
            // and called per channel, so each keeps its own state.
            let argument = KeyedData {
                key: Key::of(&(audio_key, index)),
                data: Data::Buffer(channel),
            };
            match ctx.call(index, self.inner, &[argument])?.data {
                Data::Buffer(buffer) => result_channels.push(buffer),
                Data::Value(Value::Float(FloatValue(value))) => {
                    result_channels.push(Arc::new(vec![value as f32]))
                }
                _ => {
                    return Err(internal_error!(
                        "PerChannel: inner must return Buffer or a Float value"
                    ));
                }
            }
        }

        Ok(vec![Data::MultiChannelBuffer(MultiChannelBufferData::new(
            result_channels,
        ))])
    }
}
