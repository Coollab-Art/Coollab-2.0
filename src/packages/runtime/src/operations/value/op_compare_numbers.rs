use crate::prelude::*;
use slots::prelude::{BoolValue, NumberValue, Value};

/// Whether `x` is to `y` as `comparison` says: a truth value, what a
/// Filter's predicate gives.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpCompareNumbers {
    pub label: Option<String>,
    pub x: InputPin<DtyNumber>,
    pub y: InputPin<DtyNumber>,
    pub comparison: Comparison,
}

/// How two numbers are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Comparison {
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl Comparison {
    /// Whether `x` is to `y` as it says. A NaN is neither less nor greater
    /// than anything.
    pub fn holds(self, x: f64, y: f64) -> bool {
        match self {
            Comparison::Less => x < y,
            Comparison::LessOrEqual => x <= y,
            Comparison::Greater => x > y,
            Comparison::GreaterOrEqual => x >= y,
        }
    }
}

impl Execute for OpCompareNumbers {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let NumberValue(x) = ctx.resolve(&self.x)?;
        let NumberValue(y) = ctx.resolve(&self.y)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Bool(
            BoolValue(self.comparison.holds(x, y)),
        ))]))
    }
}

impl OpTraits for OpCompareNumbers {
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
