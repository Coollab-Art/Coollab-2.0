use crate::audio::MultiChannelBufferData;
use crate::graph::OpSequence;
use crate::prelude::*;
use values::prelude::{FloatValue, Value};
use variables::prelude::VariableStore;

/// Runs `inner` once per channel of its multi-channel audio input. `inner` is a
/// mini sequence whose single `GraphInput` is fed the channel buffer each
/// iteration. See `57-PerChannel Decorator Node.md`.
#[derive(Debug, Clone)]
pub struct OpPerChannelDesc {
    pub audio: InputPin<data_type::Buffer>,
    pub inner: OpSequenceDesc,
}

impl OpPerChannelDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.audio.from]
    }
}

/// Applies an inner operation (Buffer -> Buffer or Buffer -> a Float value) to
/// each channel of a MultiChannelBuffer. The inner is a one-operation
/// `OpSequence` whose single `GraphInput` is fed the channel buffer each
/// iteration. See `57-PerChannel Decorator Node.md`.
#[derive(Debug)]
pub struct OpPerChannel {
    label: String,
    audio: InputPin<data_type::Buffer>,
    inner: OpSequence,
}

impl OpPerChannel {
    pub fn new(wgpu: &WgpuContext, desc: &OpPerChannelDesc) -> Result<Self> {
        let label = format!("PerChannel({})", desc.inner.output_label().unwrap_or("?"));
        Ok(Self {
            label,
            audio: desc.audio,
            inner: OpSequence::new(wgpu, &desc.inner)?,
        })
    }
}

impl Operation for OpPerChannel {
    fn label(&self) -> &str {
        &self.label
    }

    fn preload(&mut self, ctx: &mut PreloadContext) {
        self.inner.preload(ctx);
    }

    fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        self.inner.on_before_frame(variables);
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let channels: Vec<Arc<Vec<f32>>> = match ctx.resolve_data(self.audio.from)? {
            Data::MultiChannelBuffer(buffer) => buffer.into_channels(),
            other => {
                return Err(format!(
                    "PerChannel node expects MultiChannelBuffer input, got {other:?}"
                )
                .into());
            }
        };

        let mut result_channels: Vec<Arc<Vec<f32>>> = Vec::with_capacity(channels.len());
        for channel in channels {
            // version 0: the inner re-runs per channel anyway, cache key irrelevant.
            let supplied = VersionedData {
                data: Data::Buffer(channel),
                version: 0,
            };
            self.inner
                .execute(&[&supplied], &mut ctx.shared_context())?;
            match self
                .inner
                .output_data()
                .ok_or("PerChannel inner sequence has no output")?
            {
                Data::Buffer(buffer) => result_channels.push(buffer),
                Data::Value(Value::Float(FloatValue(value))) => {
                    result_channels.push(Arc::new(vec![value]))
                }
                _ => return Err("PerChannel: inner must return Buffer or a Float value".into()),
            }
        }

        Ok(Data::MultiChannelBuffer(MultiChannelBufferData::new(
            result_channels,
        )))
    }

    fn kind(&self) -> OpKind {
        // The inner audio ops are CPU; PerChannel runs them on the CPU per channel.
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        // The inner FFT/Volume ops are deterministic given the audio buffer, so
        // the multi-channel input's version is a sufficient cache key.
        ctx.version_from_inputs(&[self.audio.from])
    }
}
