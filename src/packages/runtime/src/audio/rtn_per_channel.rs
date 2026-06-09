use super::MultiChannelBufferData;
use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// Applies an inner node (Buffer -> Buffer or Buffer -> a Float value) to each channel of a MultiChannelBuffer.
/// See `57-PerChannel Decorator Node.md` and `84-Pure Node Inputs.md`.
#[derive(Debug)]
pub struct RtnPerChannel {
    label: String,
    inner_node: Box<dyn RuntimeNode>,
}

impl RtnPerChannel {
    pub fn new(_desc: &RtnPerChannelDesc, inner_node: Box<dyn RuntimeNode>) -> Self {
        Self {
            label: format!("PerChannel({})", inner_node.label()),
            inner_node,
        }
    }
}

impl RuntimeNode for RtnPerChannel {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(
        &mut self,
        inputs: &[&VersionedData],
        ctx: &mut ExecutionContext,
    ) -> Result<Data> {
        // Clone the multi-channel buffer's channels list (Arc-shallow per channel).
        let channels: Vec<Arc<Vec<f32>>> = match &inputs[0].data {
            Data::MultiChannelBuffer(buffer) => buffer.clone().into_channels(),
            other => {
                return Err(format!(
                    "PerChannel node expects MultiChannelBuffer input, got {other:?}"
                )
                .into());
            }
        };

        let mut result_channels: Vec<Arc<Vec<f32>>> = Vec::with_capacity(channels.len());

        for channel in channels {
            // version: 0 -- inner re-executes per channel anyway, cache key irrelevant.
            let synthetic = VersionedData {
                data: Data::Buffer(channel),
                version: 0,
            };
            let output = self.inner_node.execute(&[&synthetic], ctx)?;

            match output {
                Data::Buffer(buffer) => result_channels.push(buffer),
                Data::Value(Value::Float(FloatValue(value))) => {
                    result_channels.push(Arc::new(vec![value]))
                }
                _ => {
                    return Err("PerChannel: inner node must return Buffer or a Float value".into());
                }
            }
        }

        Ok(Data::MultiChannelBuffer(
            MultiChannelBufferData::new(result_channels),
        ))
    }

    fn kind(&self) -> NodeKind {
        self.inner_node.kind()
    }

    fn version(
        &self,
        inputs: &[&VersionedData],
        ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        // Feed the multi-channel buffer's version as the inner node's pin 0
        // version: the inner re-runs per channel; using the parent's version
        // suffices for cache-key purposes since the inner's actual data is the
        // synthetic per-channel buffer (version 0).
        let inner_pin = VersionedData {
            data: Data::Value(Value::Float(FloatValue(0.0))), // dummy; inner.version doesn't read data
            version: inputs[0].version,
        };
        let inner_version = match self.inner_node.version(&[&inner_pin], ctx)? {
            NodeVersion::DependsOn(v) => v,
            NodeVersion::AlwaysChanges => return Ok(NodeVersion::AlwaysChanges),
            NodeVersion::NeverChanges => 0,
        };
        // Hash instead of XOR: XOR of identical values cancels to 0, which would
        // make the node appear unchanged when both versions reference the same upstream.
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&inputs[0].version, &mut hasher);
        std::hash::Hash::hash(&inner_version, &mut hasher);
        Ok(NodeVersion::DependsOn(std::hash::Hasher::finish(&hasher)))
    }
}
