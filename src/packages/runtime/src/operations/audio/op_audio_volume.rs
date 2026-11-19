use crate::prelude::*;
use slots::prelude::{NumberValue, Value};

/// RMS (Root Mean Square) volume of a buffer. One column at a time: a
/// Table's columns each get their own (`DtnForEachColumn`). See
/// `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpAudioVolume {
    pub label: Option<String>,
    pub audio: InputPin<DtyBuffer<DtyNumber>>,
}

impl Execute for OpAudioVolume {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let buffer = ctx.resolve(&self.audio)?;
        let samples = buffer.elements::<f32>()?;

        let rms = if samples.is_empty() {
            0.0
        } else {
            let sum_of_squares: f32 = samples.iter().map(|&sample| sample * sample).sum();
            (sum_of_squares / samples.len() as f32).sqrt()
        };

        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Number(
            NumberValue(rms.into()),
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
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}
