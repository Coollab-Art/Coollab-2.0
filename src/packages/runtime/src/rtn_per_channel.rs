use crate::multi_channel_buffer_data::MultiChannelBufferData;
use crate::prelude::*;

/// Applies an inner node (Buffer → Buffer or Buffer → FloatNumber) to each channel of a MultiChannelBuffer.
/// See `PerChannel Decorator Node.md`.
/// Uses the "swap input" approach: temporarily replaces the input node's output
/// with a single-channel Buffer, calls the inner node, then restores the original.
#[derive(Debug)]
pub struct RtnPerChannel {
    label: String,
    input_node_idx: RuntimeNodeIndex,
    inner_node: Box<dyn RuntimeNode>,
}

impl RtnPerChannel {
    pub fn new(
        desc: &RtnPerChannelDesc,
        inner_node: Box<dyn RuntimeNode>,
    ) -> Self {
        Self {
            label: format!("PerChannel({})", inner_node.label()),
            input_node_idx: desc.input_node,
            inner_node,
        }
    }
}

impl RuntimeNode for RtnPerChannel {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        // Take the input out so we can move channels without cloning
        let original = ctx.node_outputs[self.input_node_idx.0]
            .take()
            .ok_or("PerChannel node: input node has no output")?;

        let channels = match original.data {
            RuntimeData::MultiChannelBuffer(buffer) => buffer.into_channels(),
            other => {
                // Restore before returning error
                ctx.node_outputs[self.input_node_idx.0] = Some(NodeOutput {
                    data: other,
                    ..original
                });
                return Err("PerChannel node expects MultiChannelBuffer input".into());
            }
        };

        let mut result_channels: Vec<Vec<f32>> = Vec::with_capacity(channels.len());

        for channel in channels {
            // Inject a single-channel Buffer as the input (moved, not cloned)
            ctx.node_outputs[self.input_node_idx.0] = Some(NodeOutput {
                data: RuntimeData::Buffer(channel),
                version: 0,
            });

            let output = self.inner_node.execute(ctx)?;

            match output {
                RuntimeData::Buffer(buffer) => result_channels.push(buffer),
                RuntimeData::FloatNumber(value) => result_channels.push(vec![value]),
                _ => {
                    ctx.node_outputs[self.input_node_idx.0] = None;
                    return Err("PerChannel: inner node must return Buffer or FloatNumber".into());
                }
            }
        }

        // Clear the synthetic input (the original was consumed)
        ctx.node_outputs[self.input_node_idx.0] = None;

        Ok(RuntimeData::MultiChannelBuffer(
            MultiChannelBufferData::new(result_channels),
        ))
    }

    fn kind(&self) -> NodeKind {
        self.inner_node.kind()
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let input_version = ctx.node_version(&self.input_node_idx);
        let inner_version = match self.inner_node.version(ctx)? {
            NodeVersion::DependsOn(v) => v,
            NodeVersion::AlwaysChanges => return Ok(NodeVersion::AlwaysChanges),
            NodeVersion::NeverChanges => 0,
        };
        // Hash instead of XOR: XOR of identical values cancels to 0, which would
        // make the node appear unchanged when both versions reference the same upstream.
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&input_version, &mut hasher);
        std::hash::Hash::hash(&inner_version, &mut hasher);
        Ok(NodeVersion::DependsOn(std::hash::Hasher::finish(&hasher)))
    }
}
