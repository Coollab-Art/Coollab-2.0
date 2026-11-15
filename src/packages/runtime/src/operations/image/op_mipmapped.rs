use crate::prelude::*;

/// The image with its mip chain, for a pass that samples it above level 0:
/// no other texture has one. Placed by the compiler in front of such a
/// binding only. See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
}

impl Execute for OpMipmapped {
    fn execute(&self, ctx: &mut GpuContext) -> Result<OpOutput> {
        let image = ctx.resolve(&self.image)?;
        let key = ctx.output_key(0);
        let mipmapped = image.mipmapped(key, &mut ctx.frame_context())?;
        Ok(OpOutput::Ready(vec![Data::Image(mipmapped)]))
    }
}

impl OpTraits for OpMipmapped {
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
