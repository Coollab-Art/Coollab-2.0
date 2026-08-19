use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy)]
pub enum RoundingMode {
    Truncate,
    Floor,
    Ceil,
    Round,
}

#[derive(Debug, Clone)]
pub struct OpConvertFloatToIntDesc {
    pub label: Option<String>,
    pub rounding: RoundingMode,
    pub float: InputPin<DtyFloat>,
}

impl OpConvertFloatToIntDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.float.from]
    }
}

pub type OpConvertFloatToInt = OpConvertFloatToIntDesc;

impl Operation for OpConvertFloatToIntDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Float to Int")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.float.from)?;
        let Value::Float(float) = &value else {
            return Err(format!(
                "Float-to-Int expects a Float input, got {:?}",
                DataType::of_value(&value)
            )
            .into());
        };
        Ok(vec![Data::Value(Value::Int(IntValue(float_as_int(
            float.0,
            self.rounding,
        ))))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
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
