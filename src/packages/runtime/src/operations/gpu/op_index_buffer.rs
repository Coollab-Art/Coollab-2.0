use crate::index_buffer_data::IndexBufferData;
use crate::prelude::*;
use wgpu::util::DeviceExt;

#[derive(Debug, Clone)]
pub struct OpIndexBufferDesc {
    pub label: Option<String>,
    pub data: Vec<u32>,
}

impl OpIndexBufferDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

#[derive(Debug)]
pub struct OpIndexBuffer {
    desc: OpIndexBufferDesc,
}

impl OpIndexBuffer {
    pub fn new(desc: &OpIndexBufferDesc) -> Self {
        Self { desc: desc.clone() }
    }
}

impl Operation for OpIndexBuffer {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("IndexBuffer")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let buffer = ctx
            .wgpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: self.desc.label.as_deref(),
                contents: bytemuck::cast_slice(&self.desc.data),
                usage: wgpu::BufferUsages::INDEX,
            });

        Ok(vec![Data::IndexBuffer(IndexBufferData {
            buffer,
            index_count: self.desc.data.len() as u32,
        })])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
