use crate::ir::{ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Links a vertex + fragment shader module into a render pipeline. Owns the
/// bind-group layout shapes (the frontend derives them from the render pass's
/// entries) and the output format; both flow out in the pipeline so `IrnRenderPass`
/// reuses the same layout objects. Outputs a `RenderPipeline`. See
/// `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct IrnMakeRenderPipeline {
    pub label: Option<String>,
    pub vertex_shader: IrInputPin<dtype::Shader>,
    pub fragment_shader: IrInputPin<dtype::Shader>,
    pub output_format: wgpu::TextureFormat,
    pub bind_group_layouts: Vec<BindGroupLayoutDesc>,
}

impl IrnMakeRenderPipeline {
    /// Builds the two shader pins (owning their names); the caller connects them.
    pub fn new(
        output_format: wgpu::TextureFormat,
        bind_group_layouts: Vec<BindGroupLayoutDesc>,
    ) -> Self {
        Self {
            label: None,
            vertex_shader: IrInputPin::new("vertex_shader"),
            fragment_shader: IrInputPin::new("fragment_shader"),
            output_format,
            bind_group_layouts,
        }
    }
}

impl IrNodeView for IrnMakeRenderPipeline {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(vertex_shader, fragment_shader);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::RenderPipeline)]
    }
}
