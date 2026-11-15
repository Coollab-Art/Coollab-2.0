use crate::operations::text::Segment;
use crate::prelude::*;
use values::prelude::*;

/// Evaluates a math expression to a single float. The expression references its
/// inputs by `{name}` placeholder (`floor({width}/2.0)`), baked into `segments`
/// by codegen; its label is the expression as the author wrote it.
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMathExpression {
    pub label: Option<String>,
    pub segments: Vec<Segment>,
    /// One per distinct `{name}` the expression references.
    pub inputs: Vec<InputPin<DtyFloat>>,
}

impl OpMathExpression {
    /// The expression parsed, once per run - which is when an input
    /// changed, a few microseconds next to what the result feeds.
    fn parsed(&self) -> Result<meval::Expr> {
        let expression: String = self
            .segments
            .iter()
            .map(|segment| match segment {
                Segment::Literal(literal) => literal.clone(),
                Segment::Input(index) => meval_variable(*index),
            })
            .collect();
        expression
            .parse::<meval::Expr>()
            .context("the math expression does not parse")
    }
}

impl Execute for OpMathExpression {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let expression = self.parsed()?;
        let mut context = meval::Context::new();
        context.func("floor", f64::floor);
        context.func("ceil", f64::ceil);
        context.func("round", f64::round);
        for (index, input) in self.inputs.iter().enumerate() {
            context.var(meval_variable(index), ctx.resolve(input)?.0);
        }

        let result = expression
            .eval_with_context(&context)
            .context("the math expression does not evaluate")?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Float(
            FloatValue(result),
        ))]))
    }
}

impl OpTraits for OpMathExpression {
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

/// By position, not by name: a free-form placeholder name could collide once
/// sanitized, or shadow a built-in.
fn meval_variable(index: usize) -> String {
    format!("_{index}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_expression_is_rejected() {
        let expression = OpMathExpression {
            label: None,
            segments: vec![Segment::Input(0), Segment::Literal(" +* 2".to_owned())],
            inputs: vec![InputPin::new(OutputPinRef::Source(SourceIndex(0)))],
        };
        assert!(expression.parsed().is_err());
    }
}
