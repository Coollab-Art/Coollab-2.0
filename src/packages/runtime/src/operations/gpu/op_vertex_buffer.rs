use crate::prelude::*;
use crate::vertex_buffer_data::VertexBufferData;

#[derive(Debug, Clone, InputPins)]
pub struct OpVertexBuffer {
    pub label: Option<String>,
    #[keyed_by(hash_floats)]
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
        hash_floats(data, hasher);
        element_count.hash(hasher);
    }
}

fn hash_floats<H: std::hash::Hasher>(floats: &[f32], hasher: &mut H) {
    hasher.write(bytemuck::cast_slice::<f32, u8>(floats));
}

impl Execute for OpVertexBuffer {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer =
            ctx.upload_buffer(wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&self.data))?;

        Ok(ExecuteOutcome::Ready(vec![Data::VertexBuffer(
            VertexBufferData {
                buffer,
                element_count: self.element_count,
            },
        )]))
    }
}

impl OpTraits for OpVertexBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
