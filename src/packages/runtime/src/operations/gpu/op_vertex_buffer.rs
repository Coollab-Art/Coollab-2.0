use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;

#[derive(Debug, Clone)]
pub struct OpVertexBuffer {
    pub label: Option<String>,
    pub data: Vec<f32>,
    /// How many vertices (or instances) `data` holds. Not derivable here - it
    /// takes the shader's declared attribute widths, which only the composite
    /// that reflected them knows - so it is passed down and travels on with the
    /// buffer for the render pass to draw.
    pub element_count: u32,
}

/// By hand because `f32` has no `Hash`: the vertices go in by their bytes.
impl std::hash::Hash for OpVertexBuffer {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let OpVertexBuffer {
            label,
            data,
            element_count,
        } = self;
        label.hash(hasher);
        hasher.write(bytemuck::cast_slice::<f32, u8>(data));
        element_count.hash(hasher);
    }
}

impl OpVertexBuffer {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![]
    }
}

impl Execute for OpVertexBuffer {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("VertexBuffer")
    }

    #[instrument(level = "trace", skip_all)]
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let buffer =
            ctx.upload_buffer(wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&self.data))?;

        Ok(OpOutput::Ready(vec![Data::VertexBuffer(
            VertexBufferData {
                buffer,
                element_count: self.element_count,
            },
        )]))
    }
}
