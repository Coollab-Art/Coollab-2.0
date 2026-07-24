use crate::gpu::evaluate_size_expression::{RenderSizeEvaluator, resolve_render_size_inputs};
use crate::prelude::*;
use values::prelude::*;

/// Evaluates an ISF render-size expression (`$WIDTH/2`, etc.) to an `ImageSize`
/// each frame. The render size and referenced variables flow in through pins (a
/// pure op); convert to `Vec2` via an `IrnConvert` node where a float is wanted.
#[derive(Debug, Clone)]
pub struct OpRenderSizeDesc {
    pub label: Option<String>,
    pub render_size: RenderSizeDesc,
}

impl OpRenderSizeDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.render_size.inputs()
    }
}

#[derive(Debug)]
pub struct OpRenderSize {
    desc: OpRenderSizeDesc,
    evaluator: RenderSizeEvaluator,
}

impl OpRenderSize {
    pub fn new(desc: &OpRenderSizeDesc) -> Result<Self> {
        Ok(Self {
            desc: desc.clone(),
            evaluator: RenderSizeEvaluator::new(&desc.render_size)?,
        })
    }
}

impl Operation for OpRenderSize {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("RenderSize")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let (render_size, variables) = resolve_render_size_inputs(ctx, &self.desc.render_size)?;
        let size = self.evaluator.evaluate(render_size, &variables)?;
        Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
