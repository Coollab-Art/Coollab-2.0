use crate::operations::text::default_font_system;
use crate::prelude::*;

/// The font text is set in when no font file is picked: the one bundled
/// with the runtime, parsed once and shared.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpDefaultFont {}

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
        output_types: || Some(vec![DtyFontSystem::data_type()]),
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
