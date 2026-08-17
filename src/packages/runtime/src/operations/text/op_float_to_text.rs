use crate::prelude::*;
use values::prelude::*;

/// How a float is spelled as text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FloatTextFormat {
    /// The shortest spelling that reads back as the same float (`2`, `0.1`,
    /// `-3.75`). Deterministic, and never invents digits the value doesn't have.
    #[default]
    Shortest,
    /// Always this many digits after the decimal point, rounding (`2.50`).
    Decimals(u32),
}

#[derive(Debug, Clone)]
pub struct OpFloatToTextDesc {
    pub label: Option<String>,
    pub format: FloatTextFormat,
    pub float: InputPin<DtyFloat>,
}

impl OpFloatToTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.float.from]
    }
}

pub type OpFloatToText = OpFloatToTextDesc;

impl Operation for OpFloatToTextDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Float to Text")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.float.from)?;
        let Value::Float(float) = &value else {
            return Err(format!(
                "Float-to-Text expects a Float input, got {:?}",
                DataType::of_value(&value)
            )
            .into());
        };
        Ok(vec![Data::Value(Value::String(StringValue(
            float_as_text(float.0, self.format),
        )))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

fn float_as_text(value: f32, format: FloatTextFormat) -> String {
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
