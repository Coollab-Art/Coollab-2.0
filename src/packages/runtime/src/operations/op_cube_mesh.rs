use crate::{mesh_data::MeshData, prelude::*};
use wgpu::util::DeviceExt;

#[derive(Debug, Clone)]
pub struct OpCubeMeshDesc {
    pub label: Option<String>,
}

impl OpCubeMeshDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

#[derive(Debug)]
pub struct OpCubeMesh {
    desc: OpCubeMeshDesc,
    pub vertex_buffer: Option<wgpu::Buffer>,
    pub index_buffer: Option<wgpu::Buffer>,
}

impl OpCubeMesh {
    pub fn new(desc: &OpCubeMeshDesc) -> Self {
        Self {
            desc: desc.clone(),
            vertex_buffer: None,
            index_buffer: None,
        }
    }
}

impl Operation for OpCubeMesh {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("CubeMesh")
    }

    #[instrument(skip(ctx))]
    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        // The 8 unique corners of a cube
        let vertices = [
            [-0.5, -0.5, -0.5], // 0: Left,  Bottom, Back
            [0.5, -0.5, -0.5],  // 1: Right, Bottom, Back
            [0.5, 0.5, -0.5],   // 2: Right, Top,    Back
            [-0.5, 0.5, -0.5],  // 3: Left,  Top,    Back
            [-0.5, -0.5, 0.5],  // 4: Left,  Bottom, Front
            [0.5, -0.5, 0.5],   // 5: Right, Bottom, Front
            [0.5, 0.5, 0.5],    // 6: Right, Top,    Front
            [-0.5, 0.5, 0.5],   // 7: Left,  Top,    Front
        ];

        // Map the corners into 12 triangles (36 indices)
        let indices: &[u16] = &[
            // Front face (+Z)
            4, 5, 6, 6, 7, 4, // Back face (-Z)
            1, 0, 3, 3, 2, 1, // Right face (+X)
            5, 1, 2, 2, 6, 5, // Left face (-X)
            0, 4, 7, 7, 3, 0, // Top face (+Y)
            7, 6, 2, 2, 3, 7, // Bottom face (-Y)
            0, 1, 5, 5, 4, 0,
        ];

        // We allocate buffers here (even if we are in the execute method) because this is a constant node (version never changes)
        let vertex_buffer = Some(ctx.wgpu.device.create_buffer_init(
            &wgpu::util::BufferInitDescriptor {
                label: Some("CubeMesh Vertex Buffer"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            },
        ));

        let index_buffer = Some(ctx.wgpu.device.create_buffer_init(
            &wgpu::util::BufferInitDescriptor {
                label: Some("CubeMesh Index Buffer"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            },
        ));

        let mesh_data = MeshData {
            vertex_buffer,
            index_buffer,
            num_elements: indices.len() as u64,
        };

        Ok(Data::Mesh(mesh_data))
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, _ctx: &ResolveContext) -> Result<OpVersion> {
        Ok(OpVersion::NeverChanges)
    }
}
