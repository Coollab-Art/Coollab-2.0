// See `33-Resize Node in RuntimeGraph.md`, `81-Render Size at the Output Boundary.md`,
// and `83-Node Parameters as Variables.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use variables::prelude::{EnumVariableBridge, VariableStore};

// TODO(GPU) The CPU/GPU node distinction forces an encoder flush before this node runs;
// ideally it would use the shared encoder when doing GPU work. This requires rethinking
// how encoders are shared across nodes.

#[derive(Debug)]
pub struct RtnResizeImage {
    label: String,
    input_node_idx: RuntimeNodeIndex,
    target_size: ResizeTarget,
    behaviour: ResizeBehaviourDesc,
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
            behaviour: desc.behaviour.clone(),
        }
    }
}

fn resolve_enum_source<T: EnumVariableBridge>(
    source: &Source<T>,
    variables: &dyn VariableStore,
) -> Result<T> {
    match source {
        Source::Constant(value) => Ok(*value),
        Source::Variable(id) => {
            let named_variable = variables
                .get(id)
                .ok_or_else(|| format!("ResizeImage: variable '{id}' not found"))?;
            T::from_enum_variable(&named_variable.variable)
                .map_err(|e| format!("ResizeImage: variable '{id}' {e}").into())
        }
    }
}

impl RuntimeNode for RtnResizeImage {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        // Resolve the Source-bound parameters before borrowing ctx mutably for
        // the texture work below.
        let behaviour = ResizeBehaviour {
            placement: resolve_enum_source(&self.behaviour.placement, ctx.variables)?,
            filter: resolve_enum_source(&self.behaviour.filter, ctx.variables)?,
        };
        let target_size = match self.target_size {
            ResizeTarget::Fixed(size) => size,
            ResizeTarget::RenderSize => ctx.render_size,
        };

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

        let resized = input_image.resized(target_size, behaviour, &mut ctx.texture_context())?;
        Ok(RuntimeData::Image(resized))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(&self, ctx: &VersionContext) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        ctx.hash_inputs([&self.input_node_idx], &mut hasher)?;
        self.target_size.hash(&mut hasher);
        // When the target is the ambient render size, the resolved size isn't in
        // `self.target_size` - hash the live render size so a resize follows it.
        if matches!(self.target_size, ResizeTarget::RenderSize) {
            ctx.render_size.hash(&mut hasher);
        }
        ctx.hash_source(&self.behaviour.placement, &mut hasher);
        ctx.hash_source(&self.behaviour.filter, &mut hasher);
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}
