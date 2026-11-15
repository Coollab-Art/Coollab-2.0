use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl Execute for OpUninitializedDepth {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let size = ctx.resolve(&self.size)?.0;
        let texture = ctx.acquire_texture(&uninitialized_depth_spec(size, self.format))?;
        Ok(ExecuteOutcome::Ready(vec![Data::Image(ImageData::from_gpu(
            ctx.output_key(0),
            texture,
            ColorSpace::LinearRgb,
        ))]))
    }
}

impl OpTraits for OpUninitializedDepth {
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

/// The texture an `OpUninitializedDepth` acquires.
pub(crate) fn uninitialized_depth_spec(
    size: ImageSize,
    format: wgpu::TextureFormat,
) -> TextureSpec {
    TextureSpec {
        size,
        format,
        // COPY_SRC/COPY_DST so `ImageData::into_writable` can copy a shared depth
        // buffer via `copy_texture_to_texture` (depth formats can't blit).
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        mip_level_count: 1,
    }
}
