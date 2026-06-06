// See `33-Resize Node in RuntimeGraph.md` and `81-Render Size at the Output Boundary.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use utils::ImageSize;

// TODO(GPU) The CPU/GPU node distinction forces an encoder flush before this node runs;
// ideally it would use the shared encoder when doing GPU work. This requires rethinking
// how encoders are shared across nodes.

/// Runtime materialization of `RtnResizeImageDesc`. Resizes its input image to
/// an explicit `target_size` using the configured placement and filter.
/// Fitting the graph *output* to the requested render size is handled by the
/// runtime at the output boundary, not by this node.
/// See `81-Render Size at the Output Boundary.md`.
#[derive(Debug)]
pub struct RtnResizeImage {
    label: String,
    input_node_idx: RuntimeNodeIndex,
    target_size: ImageSize,
    behaviour: ResizeBehaviour,
}

impl RtnResizeImage {
    pub fn new(desc: &RtnResizeImageDesc) -> Self {
        let label = desc
            .label
            .clone()
            .unwrap_or_else(|| "ResizeImage".to_string());
        Self {
            label,
            input_node_idx: desc.input_node,
            target_size: desc.target_size,
            behaviour: desc.behaviour,
        }
    }
}

impl RuntimeNode for RtnResizeImage {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let input_idx = self.input_node_idx;
        let input_output = ctx.node_outputs[input_idx.0]
            .as_ref()
            .ok_or("ResizeImage node: input not found in cache")?;
        let RuntimeData::Image(input_image) = &input_output.data else {
            return Err("ResizeImage node: input is not an image".into());
        };
        // Clone to release the borrow on ctx so we can pass ctx fields to resized().
        let input_image = input_image.clone();

        // TODO(GPU) benchmark to see if uploadGpu+resizeGpu+download is faster than CPU resize
        // TODO(GPU) should'nt do this as_gpu_texture hack here, resized() should now what the fastest is and use that
        // Ensure GPU texture exists so resized() takes the fast GPU blit path
        // instead of the slow CPU resize path (important for large video frames).
        input_image.as_gpu_texture(&mut ctx.texture_context())?;

        let resized =
            input_image.resized(self.target_size, self.behaviour, &mut ctx.texture_context())?;
        Ok(RuntimeData::Image(resized))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_inputs([&self.input_node_idx], &mut hasher)?;
        self.target_size.hash(&mut hasher);
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}
