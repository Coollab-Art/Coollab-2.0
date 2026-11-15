use crate::prelude::*;

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpColorAttachment {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub clear_color: Option<InputPin<DtyColor>>,
}

impl Execute for OpColorAttachment {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let image = ctx.resolve(&self.image)?;
        let load = match &self.clear_color {
            Some(clear_color) => {
                let color = ctx.resolve(clear_color)?;
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: color.r as f64,
                    g: color.g as f64,
                    b: color.b as f64,
                    a: color.a as f64,
                })
            }
            // No clear-color pin: load what is there.
            None => wgpu::LoadOp::Load,
        };
        let ops = wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        };

        Ok(ExecuteOutcome::Ready(vec![Data::ColorAttachment(
            ColorAttachmentData { image, ops },
        )]))
    }
}

impl OpTraits for OpColorAttachment {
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
