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

impl std::hash::Hash for OpVertexBufferDesc {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.label.hash(hasher);
        hasher.write(bytemuck::cast_slice::<f32, u8>(&self.data));
        self.element_count.hash(hasher);
    }
}

impl OpVertexBufferDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

pub type OpVertexBuffer = OpVertexBufferDesc;

impl Operation for OpVertexBufferDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("VertexBuffer")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let buffer = ctx
            .gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: self.label.as_deref(),
                contents: bytemuck::cast_slice(&self.data),
                usage: wgpu::BufferUsages::VERTEX,
            });

        Ok(vec![Data::VertexBuffer(VertexBufferData {
            buffer,
            element_count: self.element_count,
        })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
