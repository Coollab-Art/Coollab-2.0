use crate::operations::text::default_font_system;
use crate::prelude::*;

/// The font text is set in when no font file is picked: the one bundled
/// with the runtime, parsed once and shared.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDefaultFont {
    pub label: Option<String>,
}

impl Execute for OpDefaultFont {
    fn execute(&self, _ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        Ok(ExecuteOutcome::Ready(vec![Data::FontSystem(
            default_font_system(),
        )]))
    }
}

impl OpTraits for OpDefaultFont {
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
