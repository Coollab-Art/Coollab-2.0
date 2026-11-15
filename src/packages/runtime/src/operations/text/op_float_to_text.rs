use crate::prelude::*;
use values::prelude::*;

/// How a float is spelled as text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FloatTextFormat {
    /// The shortest spelling that reads back as the same float (`2`, `0.1`,
    /// `-3.75`). Deterministic, and never invents digits the value doesn't have.
    #[default]
    Shortest,
    /// Always this many digits after the decimal point, rounding (`2.50`).
    Decimals(u32),
}

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpFloatToText {
    pub label: Option<String>,
    pub format: FloatTextFormat,
    pub float: InputPin<DtyFloat>,
}

impl Execute for OpFloatToText {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let float = ctx.resolve(&self.float)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::String(
            StringValue(float_as_text(float.0, self.format)),
        ))]))
    }
}

impl OpTraits for OpFloatToText {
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

fn float_as_text(value: f64, format: FloatTextFormat) -> String {
    match format {
        FloatTextFormat::Shortest => format!("{value}"),
        FloatTextFormat::Decimals(decimals) => format!("{value:.*}", decimals as usize),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortest_spells_a_value_with_no_digits_it_does_not_have() {
        assert_eq!(float_as_text(2.0, FloatTextFormat::Shortest), "2");
        assert_eq!(float_as_text(-3.75, FloatTextFormat::Shortest), "-3.75");
        assert_eq!(float_as_text(0.5, FloatTextFormat::Shortest), "0.5");
    }

    #[test]
    fn decimals_pads_and_rounds_to_a_fixed_width() {
        assert_eq!(float_as_text(2.0, FloatTextFormat::Decimals(2)), "2.00");
        assert_eq!(float_as_text(2.567, FloatTextFormat::Decimals(2)), "2.57");
        assert_eq!(float_as_text(2.567, FloatTextFormat::Decimals(0)), "3");
    }

    // Both spellings keep the sign, which is what tells -0 from 0 in a snapshot.
    #[test]
    fn negative_zero_keeps_its_sign() {
        assert_eq!(float_as_text(-0.0, FloatTextFormat::Shortest), "-0");
        assert_eq!(float_as_text(-0.0, FloatTextFormat::Decimals(1)), "-0.0");
    }
}
