use crate::audio::MultiChannelBufferData;
use crate::graph::RtFunction;
use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// Runs `inner` once per channel of its multi-channel audio input. `inner` is a
/// mini sequence whose single `GraphInput` is fed the channel buffer each
/// iteration. See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpPerChannelDesc {
    pub audio: InputPin<DtyMultiChannelBuffer>,
    pub inner: RtFunctionDesc,
}

impl OpPerChannelDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

/// Applies an inner operation (Buffer -> Buffer or Buffer -> a Float value) to
/// each channel of a MultiChannelBuffer. The inner is a one-operation
/// `RtFunction` whose single `GraphInput` is fed the channel buffer each
/// iteration. See `57-PerChannel Decorator Node.md`.
#[derive(Debug)]
pub struct OpPerChannel {
    label: String,
    audio: InputPin<DtyMultiChannelBuffer>,
    inner: RtFunction,
}

impl OpPerChannel {
    pub fn new(gpu: &GpuDevice, desc: &OpPerChannelDesc) -> Result<Self> {
        let label = format!("PerChannel({})", desc.inner.output_label().unwrap_or("?"));
        Ok(Self {
            label,
            audio: desc.audio,
            inner: RtFunction::new(gpu, &desc.inner)?,
        })
    }
}

impl Operation for OpPerChannel {
    fn label(&self) -> &str {
        &self.label
    }

    fn live_functions(&self) -> Vec<&RtFunction> {
        vec![&self.inner]
    }

    fn live_functions_mut(&mut self) -> Vec<&mut RtFunction> {
        vec![&mut self.inner]
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let audio_key = ctx.key_of(self.audio.from)?;
        let channels = ctx.resolve(&self.audio)?.into_channels();

        let mut result_channels: Vec<Arc<Vec<f32>>> = Vec::with_capacity(channels.len());
        for (index, channel) in channels.into_iter().enumerate() {
            // Keyed per channel, so the inner function's ops run for each.
            let argument = KeyedData {
                key: Key::of(&(audio_key, index)),
                data: Data::Buffer(channel),
            };
            self.inner.execute(&[argument], &mut ctx.shared_context())?;
            match self
                .inner
                .output_data()
                .internal_context("PerChannel inner sequence has no output")?
            {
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

    fn kind(&self) -> OpKind {
        // The inner audio ops are CPU; PerChannel runs them on the CPU per channel.
        OpKind::Cpu
    }
}
