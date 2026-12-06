use crate::operations::text::{Segment, bake_template, names_used_in_template};
use crate::prelude::*;
use slots::prelude::*;

/// Evaluates a math expression to a single float. The expression references its
/// inputs by `{name}` placeholder (`floor({width}/2.0)`), baked into `segments`
/// by codegen; its origin's label is the expression as the author wrote it.
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpMathExpression {
    pub segments: Vec<Segment>,
    /// One per distinct `{name}` the expression references.
    pub inputs: Vec<InputPin<DtyNumber>>,
}

/// Errs where `expression`, reading its inputs by `{name}` placeholder, is no math expression
/// [`OpMathExpression`] evaluates: what a file declaring one checks as it loads.
pub fn verify_math_expression(expression: &str) -> Result<()> {
    let segments = bake_template(expression, &names_used_in_template(expression))?;
    parsed(&segments).map(|_| ())
}

/// The expression of `segments` parsed, once per run - which is when an input changed, a few
/// microseconds next to what the result feeds.
fn parsed(segments: &[Segment]) -> Result<meval::Expr> {
    let expression: String = (segments.iter())
        .map(|segment| match segment {
            Segment::Literal(literal) => literal.clone(),
            Segment::Input(index) => meval_variable(*index),
        })
        .collect();
    expression
        .parse::<meval::Expr>()
        .context("the math expression does not parse")
}

impl Execute for OpMathExpression {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let expression = parsed(&self.segments)?;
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
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Number(
            NumberValue(result),
        ))]))
    }
}

impl OpTraits for OpMathExpression {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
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
        let segments = [Segment::Input(0), Segment::Literal(" +* 2".to_owned())];
        assert!(parsed(&segments).is_err());
        assert!(verify_math_expression("{reach} +* 2").is_err());
        assert!(verify_math_expression("{reach} + {footprint}").is_ok());
    }
}
