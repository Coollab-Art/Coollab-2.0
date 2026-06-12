// See `33-Resize Node in RuntimeGraph.md`, `81-Render Size at the Output Boundary.md`,
// and `83-Node Parameters as Variables.md`

use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use values::prelude::EnumValueBridge;
use variables::prelude::VariableStore;

// TODO(GPU) The CPU/GPU node distinction forces an encoder flush before this node runs;
// ideally it would use the shared encoder when doing GPU work. This requires rethinking
// how encoders are shared across nodes.

#[derive(Debug)]
pub struct RtnResizeImage {
    label: String,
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
            target_size: desc.target_size,
            behaviour: desc.behaviour.clone(),
        }
    }
}

fn resolve_enum_source<T: EnumValueBridge>(
    source: &DataSource,
    variables: &dyn VariableStore,
) -> Result<T> {
    match source {
        DataSource::Constant(value) => {
            T::from_value(value).map_err(|e| format!("ResizeImage: {e}").into())
        }
        DataSource::Variable(id) => {
            let named_variable = variables
                .get(id)
                .ok_or_else(|| format!("ResizeImage: variable '{id}' not found"))?;
            T::from_value(named_variable.value.value())
                .map_err(|e| format!("ResizeImage: variable '{id}' {e}").into())
        }
        other => Err(format!(
            "ResizeImage: enum parameter source {other:?} is not a constant or variable (compiler bug)"
        )
        .into()),
    }
}

impl RuntimeNode for RtnResizeImage {
    fn label(&self) -> &str {
        &self.label
    }

    fn execute(
        &mut self,
        inputs: &[&VersionedData],
        ctx: &mut ExecutionContext,
    ) -> Result<Data> {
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

        let Data::Image(input_image) = &inputs[0].data else {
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
        Ok(Data::Image(resized))
    }

    fn kind(&self) -> NodeKind {
        NodeKind::Cpu
    }

    fn version(
        &self,
        inputs: &[&VersionedData],
        ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        let mut hasher = DefaultHasher::new();
        inputs[0].version.hash(&mut hasher);
        self.target_size.hash(&mut hasher);
        // When the target is the ambient render size, the resolved size isn't in
        // `self.target_size` - hash the live render size so a resize follows it.
        if matches!(self.target_size, ResizeTarget::RenderSize) {
            ctx.render_size.hash(&mut hasher);
        }
        ctx.hash_data_source(&self.behaviour.placement, &mut hasher);
        ctx.hash_data_source(&self.behaviour.filter, &mut hasher);
        Ok(NodeVersion::DependsOn(hasher.finish()))
    }
}
