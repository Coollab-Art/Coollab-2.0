use crate::prelude::*;
use values::prelude::{FloatValue, Value};

/// RMS (Root Mean Square) volume of a single-channel Buffer. Use PerChannel to
/// apply to multi-channel data. See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAudioVolume {
    pub label: Option<String>,
    pub audio: InputPin<DtyBuffer>,
}

impl Execute for OpAudioVolume {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let samples = ctx.resolve(&self.audio)?;

        let rms = if samples.is_empty() {
            0.0
        } else {
            let sum_of_squares: f32 = samples.iter().map(|&sample| sample * sample).sum();
            (sum_of_squares / samples.len() as f32).sqrt()
        };

        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Float(
            FloatValue(rms.into()),
        ))]))
    }
}

impl OpTraits for OpAudioVolume {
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
