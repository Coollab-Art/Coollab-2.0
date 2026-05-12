// See `33-Resize Node in RuntimeGraph.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};

// TODO(GPU) The CPU/GPU node distinction forces an encoder flush before this node runs;
// ideally it would use the shared encoder when doing GPU work. This requires rethinking
// how encoders are shared across nodes.

/// Runtime materialization of `RtnResizeToRenderSizeDesc`. Resizes its input
/// image to match the active `render_size` using the configured placement and
/// filter. See `Post-Mortems/33-Resize Node in RuntimeGraph.md`.
#[derive(Debug)]
pub struct RtnResizeToRenderSize {
    label: String,
    input_node_idx: RuntimeNodeIndex,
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
            input_node_idx: desc.input_node,
            behaviour: desc.behaviour,
        }
    }
}

impl RuntimeNode for RtnResizeToRenderSize {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let input_idx = self.input_node_idx;
        let input_output = ctx.node_outputs[input_idx.0]
            .as_ref()
            .ok_or("ResizeToRenderSize node: input not found in cache")?;
        let RuntimeData::Image(input_image) = &input_output.data else {
            return Err("ResizeToRenderSize node: input is not an image".into());
        };
        // Clone to release the borrow on ctx so we can pass ctx fields to resized().
        let input_image = input_image.clone();

        // TODO(GPU) benchmark to see if uploadGpu+resizeGpu+download is faster than CPU resize
        // TODO(GPU) should'nt do this as_gpu_texture hack here, resized() should now what the fastest is and use that
        // Ensure GPU texture exists so resized() takes the fast GPU blit path
        // instead of the slow CPU resize path (important for large video frames).
        input_image.as_gpu_texture(ctx.wgpu, ctx.texture_pool, ctx.mipmap_generator)?;

        let resized = input_image.resized(
            ctx.render_size,
            self.behaviour,
            ctx.wgpu,
            ctx.texture_pool,
            ctx.mipmap_generator,
            ctx.blitter_cache,
        )?;
        Ok(RuntimeData::Image(resized))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_inputs([&self.input_node_idx], &mut hasher)?;
        ctx.render_size.hash(&mut hasher);
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}
