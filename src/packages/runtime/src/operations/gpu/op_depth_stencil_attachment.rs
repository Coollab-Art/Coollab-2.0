use crate::prelude::*;

/// Resolves a depth texture + its load/clear ops into a `Data::DepthStencilAttachment`
/// for the render pass. Mirror of `OpColorAttachment`. See
/// `128-Depth-Stencil Attachment.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDepthStencilAttachment {
    pub label: Option<String>,
    pub depth: InputPin<DtyDepth>,
    pub clear_depth: Option<InputPin<DtyFloat>>,
}

impl Execute for OpDepthStencilAttachment {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.depth)?;

        // A connected clear value clears the depth to it; otherwise the pass loads
        // (preserves) the incoming depth - the cross-pass depth-reuse case.
        let load = match &self.clear_depth {
            Some(clear_depth) => wgpu::LoadOp::Clear(ctx.resolve(clear_depth)?.0 as f32),
            None => wgpu::LoadOp::Load,
        };

        Ok(ExecuteOutcome::Ready(vec![Data::DepthStencilAttachment(
            DepthStencilAttachmentData {
                image,
                depth_ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            },
        )]))
    }
}

impl OpTraits for OpDepthStencilAttachment {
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
