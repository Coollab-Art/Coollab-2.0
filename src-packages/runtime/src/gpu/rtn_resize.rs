// See `Resize Node in RuntimeGraph.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};

// TODO The CPU/GPU node distinction forces an encoder flush before this node runs;
// ideally it would use the shared encoder when doing GPU work. This requires rethinking
// how encoders are shared across nodes.

#[derive(Debug)]
pub struct RtnResizeToRenderSize {
    label: String,
    input_node: RuntimeNodeId,
    behaviour: ResizeBehaviour,
}

impl RtnResizeToRenderSize {
    pub fn new(desc: &RtnResizeToRenderSizeDesc) -> Self {
        let label = desc
            .label
            .clone()
            .unwrap_or_else(|| "ResizeToRenderSize".to_string());
        Self {
            label,
            input_node: desc.input_node.clone(),
            behaviour: desc.behaviour,
        }
    }
}

impl RuntimeNode for RtnResizeToRenderSize {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let input_idx = *ctx
            .id_to_index
            .get(&self.input_node)
            .ok_or_else(|| {
                format!(
                    "ResizeToRenderSize node: input node {:?} not found in graph",
                    self.input_node
                )
            })?;
        let input_output = ctx
            .node_outputs
            .get(&input_idx)
            .ok_or("ResizeToRenderSize node: input not found in cache")?;
        let RuntimeData::Image(input_image) = &input_output.data else {
            return Err("ResizeToRenderSize node: input is not an image".into());
        };
        // Clone to release the borrow on ctx so we can pass ctx fields to resized().
        let input_image = input_image.clone();

        let resized = input_image.resized(
            ctx.render_size,
            self.behaviour,
            ctx.wgpu,
            ctx.texture_pool,
            ctx.mipmap_generator,
        )?;
        Ok(RuntimeData::Image(resized))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        ctx.node_version(&self.input_node).hash(&mut hasher);
        ctx.render_size.hash(&mut hasher);
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}
