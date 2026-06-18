// See `33-Resize Node in OpSequence.md`, `81-Render Size at the Output Boundary.md`,
// and `83-Node Parameters as Variables.md`

use crate::prelude::*;
use values::prelude::{EnumValueBridge, Value};

/// For deliberate, in-graph resizing to a chosen resolution. NOT how the graph
/// output is fit to the requested render size - the runtime does that at the
/// output boundary. See `81-Render Size at the Output Boundary.md`.
#[derive(Debug, Clone)]
pub struct OpResizeImageDesc {
    pub label: Option<String>,
    pub image: InputPin<data_type::Image>,
    pub target_size: InputPin<data_type::ImageSize>,
    pub behaviour: ResizeBehaviourDesc,
}

impl OpResizeImageDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![
            self.image.from,
            self.target_size.from,
            self.behaviour.placement.from,
            self.behaviour.filter.from,
        ]
    }
}

// TODO(GPU) The CPU/GPU node distinction forces an encoder flush before this node runs;
// ideally it would use the shared encoder when doing GPU work. This requires rethinking
// how encoders are shared across nodes.

#[derive(Debug)]
pub struct OpResizeImage {
    desc: OpResizeImageDesc,
}

impl OpResizeImage {
    pub fn new(desc: &OpResizeImageDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

fn resolve_enum<T: EnumValueBridge>(ctx: &GpuContext, pin: InputPin<data_type::Enum>) -> Result<T> {
    let value = ctx.resolve_value(pin.from)?;
    T::from_value(&value).map_err(|e| format!("ResizeImage: {e}").into())
}

impl Operation for OpResizeImage {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("ResizeImage")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        // Resolve parameters before borrowing ctx mutably for the texture work.
        let behaviour = ResizeBehaviour {
            placement: resolve_enum(ctx, self.desc.behaviour.placement)?,
            filter: resolve_enum(ctx, self.desc.behaviour.filter)?,
        };
        let target_size = {
            let value = ctx.resolve_value(self.desc.target_size.from)?;
            let Value::ImageSize(size) = value else {
                return Err(format!(
                    "ResizeImage target_size pin fed by non-ImageSize value {value:?} (compiler bug)"
                )
                .into());
            };
            size.0
        };

        // resolve_image gives us the GPU texture; pull the source ImageData so
        // `resized()` can take the fast GPU blit path.
        let Data::Image(input_image) = ctx.resolve_data(self.desc.image.from)? else {
            return Err("ResizeImage node: input is not an image".into());
        };

        // TODO(GPU) benchmark to see if uploadGpu+resizeGpu+download is faster than CPU resize.
        // Ensure GPU texture exists so resized() takes the fast GPU blit path.
        input_image.as_gpu_texture(&mut ctx.texture_context())?;

        let resized = input_image.resized(target_size, behaviour, &mut ctx.texture_context())?;
        Ok(Data::Image(resized))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
