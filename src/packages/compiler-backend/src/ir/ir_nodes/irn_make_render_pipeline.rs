use crate::ir::{impl_ir_node, InputPinView, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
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
    pub output_format: wgpu::TextureFormat,
    pub bind_group_layouts: Vec<BindGroupLayoutDesc>,
    pub input_pins: MakeRenderPipelinePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct MakeRenderPipelinePins {
    pub vertex_shader: IrInputPin<dtype::Shader>,
    pub fragment_shader: IrInputPin<dtype::Shader>,
}

impl IrnMakeRenderPipeline {
    pub fn new(
        output_format: wgpu::TextureFormat,
        bind_group_layouts: Vec<BindGroupLayoutDesc>,
    ) -> Self {
        Self {
            label: None,
            output_format,
            bind_group_layouts,
            input_pins: MakeRenderPipelinePins::default(),
        }
    }
}

impl IrNodeView for IrnMakeRenderPipeline {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnMakeRenderPipeline => RenderPipeline, MakeRenderPipeline);
