use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;
use wgpu::util::DeviceExt;

#[derive(Debug, Clone)]
pub struct OpVertexBufferDesc {
    pub label: Option<String>,
    pub data: Vec<f32>,
    /// How many vertices (or instances) `data` holds. Not derivable here - it
    /// takes the shader's declared attribute widths, which only the composite
    /// that reflected them knows - so it is passed down and travels on with the
    /// buffer for the render pass to draw.
    pub element_count: u32,
}

impl OpVertexBufferDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

#[derive(Debug)]
pub struct OpVertexBuffer {
    desc: OpVertexBufferDesc,
}

impl OpVertexBuffer {
    pub fn new(desc: &OpVertexBufferDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

impl Operation for OpVertexBuffer {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("VertexBuffer")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let buffer = ctx
            .wgpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: self.desc.label.as_deref(),
                contents: bytemuck::cast_slice(&self.desc.data),
                usage: wgpu::BufferUsages::VERTEX,
            });

        Ok(vec![Data::VertexBuffer(VertexBufferData {
            buffer,
            element_count: self.desc.element_count,
        })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
