use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy, Hash)]
pub enum RoundingMode {
    Truncate,
    Floor,
    Ceil,
    Round,
}

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertFloatToInt {
    pub label: Option<String>,
    pub rounding: RoundingMode,
    pub float: InputPin<DtyFloat>,
}

impl Execute for OpConvertFloatToInt {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let float = ctx.resolve(&self.float)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Int(IntValue(
            float_as_int(float.0, self.rounding),
        )))]))
    }
}

impl OpTraits for OpConvertFloatToInt {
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

fn float_as_int(value: f64, rounding: RoundingMode) -> i64 {
    let rounded = match rounding {
        RoundingMode::Truncate => value.trunc(),
        RoundingMode::Floor => value.floor(),
        RoundingMode::Ceil => value.ceil(),
        RoundingMode::Round => value.round(),
    };
    // A float cast saturates at the i64 bounds, and NaN becomes 0.
    rounded as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_a_positive_float_each_way() {
        assert_eq!(float_as_int(2.6, RoundingMode::Truncate), 2);
        assert_eq!(float_as_int(2.6, RoundingMode::Floor), 2);
        assert_eq!(float_as_int(2.6, RoundingMode::Ceil), 3);
        assert_eq!(float_as_int(2.6, RoundingMode::Round), 3);
        assert_eq!(float_as_int(2.4, RoundingMode::Round), 2);
    }

    /// The sign survives - the old float-to-*uint* node clamped negatives to 0,
    /// which silently turned a valid negative into a wrong answer.
    #[test]
    fn a_negative_float_rounds_the_same_way_as_a_positive_one() {
        assert_eq!(float_as_int(-2.6, RoundingMode::Truncate), -2);
        assert_eq!(float_as_int(-2.6, RoundingMode::Floor), -3);
        assert_eq!(float_as_int(-2.6, RoundingMode::Ceil), -2);
        assert_eq!(float_as_int(-2.6, RoundingMode::Round), -3);
    }
}
