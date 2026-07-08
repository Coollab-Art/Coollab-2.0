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
pub struct IrnRenderPipeline {
    pub label: Option<String>,
    pub output_format: wgpu::TextureFormat,
    pub depth_format: Option<wgpu::TextureFormat>,
    pub bind_group_layouts: Vec<BindGroupLayoutDesc>,
    pub vertex_buffer_layouts: Vec<IrInputPin<dtype::VertexBufferLayout>>,
    pub input_pins: RenderPipelinePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct RenderPipelinePins {
    pub vertex_shader: IrInputPin<dtype::Shader>,
    pub fragment_shader: IrInputPin<dtype::Shader>,
}

impl IrnRenderPipeline {
    pub fn new(
        output_format: wgpu::TextureFormat,
        depth_format: Option<wgpu::TextureFormat>,
        bind_group_layouts: Vec<BindGroupLayoutDesc>,
    ) -> Self {
        Self {
            label: None,
            output_format,
            depth_format,
            bind_group_layouts,
            vertex_buffer_layouts: Vec::new(),
            input_pins: RenderPipelinePins::default(),
        }
    }
}

impl IrNodeView for IrnRenderPipeline {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins = self.input_pins.views();
        pins.extend(
            self.vertex_buffer_layouts
                .iter()
                .map(|p| p as &dyn InputPinView),
        );
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins = self.input_pins.views_mut();
        pins.extend(
            self.vertex_buffer_layouts
                .iter_mut()
                .map(|p| p as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnRenderPipeline => RenderPipeline, RenderPipeline);
