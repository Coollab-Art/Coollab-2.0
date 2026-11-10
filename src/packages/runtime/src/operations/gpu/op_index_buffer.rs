use crate::index_buffer_data::IndexBufferData;
use crate::prelude::*;

/// Index data in one of the two widths wgpu accepts, keeping the format and the
/// bytes it describes in one value so they cannot disagree. The two variants are
/// the complete set - WebGPU defines no other index format.
///
/// Picking a width is the caller's explicit choice - name the variant, or ask
/// for `narrowest`. What there is deliberately *no* path to is a silent
/// normalization on construction, which would rewrite what an author stated
/// (`163-Self-Describing Geometry Buffers.md`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IndexData {
    U16(Vec<u16>),
    U32(Vec<u32>),
}

impl IndexData {
    /// The narrowest width that holds `indices` losslessly. Halves the buffer for
    /// any mesh under 65536 vertices, which is most of them, and cannot change a
    /// render - the `renderer_3d/index_format` test draws the same quad through
    /// both widths against one reference image.
    ///
    /// The name is the policy, which is why this is a constructor rather than
    /// something `U32` does to itself: a caller that means "32-bit whatever the
    /// values" still says so and is left alone.
    pub fn narrowest(indices: Vec<u32>) -> Self {
        match indices.iter().all(|index| *index <= u16::MAX as u32) {
            true => Self::U16(indices.into_iter().map(|index| index as u16).collect()),
            false => Self::U32(indices),
        }
    }

    pub fn format(&self) -> wgpu::IndexFormat {
        match self {
            Self::U16(_) => wgpu::IndexFormat::Uint16,
            Self::U32(_) => wgpu::IndexFormat::Uint32,
        }
    }

    pub fn count(&self) -> u32 {
        match self {
            Self::U16(indices) => indices.len() as u32,
            Self::U32(indices) => indices.len() as u32,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::U16(indices) => bytemuck::cast_slice(indices),
            Self::U32(indices) => bytemuck::cast_slice(indices),
        }
    }
}

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpIndexBuffer {
    pub label: Option<String>,
    pub data: IndexData,
}

impl Execute for OpIndexBuffer {
    #[instrument(level = "trace", skip_all)]
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let buffer = ctx.upload_buffer(wgpu::BufferUsages::INDEX, self.data.bytes())?;

        Ok(OpOutput::Ready(vec![Data::IndexBuffer(IndexBufferData {
            buffer,
            index_count: self.data.count(),
            format: self.data.format(),
        })]))
    }
}

impl OpTraits for OpIndexBuffer {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The boundary is `u16::MAX` inclusive - 65535 is representable, 65536 is
    /// the first value that forces the wide format.
    #[test]
    fn narrowest_picks_the_width_by_the_largest_index() {
        assert_eq!(
            IndexData::narrowest(vec![0, 65535]),
            IndexData::U16(vec![0, 65535])
        );
        assert_eq!(
            IndexData::narrowest(vec![0, 65536]),
            IndexData::U32(vec![0, 65536])
        );
        // Empty indices draw nothing, and the narrow format is as good as any.
        assert_eq!(IndexData::narrowest(vec![]), IndexData::U16(vec![]));
    }
}
