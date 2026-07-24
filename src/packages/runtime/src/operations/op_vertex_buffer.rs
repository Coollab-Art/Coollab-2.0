use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;
use wgpu::util::DeviceExt;

#[derive(Debug, Clone)]
pub struct OpVertexBufferDesc {
    pub label: Option<String>,
    pub data: Vec<f32>,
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

        // Hardcoded default layout for now
        let layout = wgpu::VertexBufferLayout {
            array_stride: (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        };

        Ok(vec![Data::VertexBuffer(VertexBufferData {
            buffer,
            layout,
            vertex_count: (self.desc.data.len() / 3) as u32,
        })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
