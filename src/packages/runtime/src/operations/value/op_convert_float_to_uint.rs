use crate::prelude::*;
use values::prelude::*;

#[derive(Debug, Clone, Copy)]
pub enum RoundingMode {
    Truncate,
    Floor,
    Ceil,
    Round,
}

/// Negatives clamp to 0.
#[derive(Debug, Clone)]
pub struct OpConvertFloatToUintDesc {
    pub label: Option<String>,
    pub rounding: RoundingMode,
    pub float: InputPin<DtyFloat>,
}

impl OpConvertFloatToUintDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.float.from]
    }
}

pub type OpConvertFloatToUint = OpConvertFloatToUintDesc;

impl Operation for OpConvertFloatToUintDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Float to Uint")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.float.from)?;
        let Value::Float(float) = &value else {
            return Err(format!(
                "Float-to-Uint expects a Float input, got {:?}",
                DataType::of_value(&value)
            )
            .into());
        };
        Ok(vec![Data::Value(Value::Uint(UintValue(float_as_uint(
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

fn float_as_uint(value: f32, rounding: RoundingMode) -> u32 {
    let rounded = match rounding {
        RoundingMode::Truncate => value.trunc(),
        RoundingMode::Floor => value.floor(),
        RoundingMode::Ceil => value.ceil(),
        RoundingMode::Round => value.round(),
    };
    // A float cast saturates, so this only has to state the intent for negatives.
    rounded.max(0.) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_a_positive_float_each_way() {
        assert_eq!(float_as_uint(2.6, RoundingMode::Truncate), 2);
        assert_eq!(float_as_uint(2.6, RoundingMode::Floor), 2);
        assert_eq!(float_as_uint(2.6, RoundingMode::Ceil), 3);
        assert_eq!(float_as_uint(2.6, RoundingMode::Round), 3);
        assert_eq!(float_as_uint(2.4, RoundingMode::Round), 2);
    }

    #[test]
    fn every_mode_clamps_a_negative_to_zero() {
        for rounding in [
            RoundingMode::Truncate,
            RoundingMode::Floor,
            RoundingMode::Ceil,
            RoundingMode::Round,
        ] {
            assert_eq!(float_as_uint(-0.5, rounding), 0);
            assert_eq!(float_as_uint(-3.7, rounding), 0);
        }
    }
}
