use crate::operations::text::{TemplateSegment, parse_template};
use crate::prelude::*;
use values::prelude::*;

/// Evaluates a math expression to a single float. The expression references its
/// inputs by `{name}` placeholder (`floor({width}/2.0)`).
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone, Hash)]
pub struct OpMathExpressionDesc {
    pub label: Option<String>,
    /// Raw expression, placeholders included (e.g. `"floor({width}/2.0)"`).
    pub expression: String,
    /// One entry per distinct `{name}` the expression references.
    pub named_inputs: Vec<MathExpressionInput>,
}

/// A `{name}` referenced in an expression, fed by a pin.
#[derive(Debug, Clone, Hash)]
pub struct MathExpressionInput {
    /// Name used in the expression (e.g. "blurAmount" from `{blurAmount}`).
    pub name_in_expression: String,
    pub pin: InputPin<DtyFloat>,
}

impl OpMathExpressionDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.named_inputs
            .iter()
            .map(|input| input.pin.from)
            .collect()
    }
}

pub type OpMathExpression = OpMathExpressionDesc;

impl OpMathExpressionDesc {
    /// The expression with every `{name}` rewritten to `meval_variable` of
    /// the input feeding it, checked to parse: what meval evaluates. Done
    /// when the op runs, which is when an input changed - a few
    /// microseconds next to what the result feeds.
    fn meval_expression(&self) -> Result<String> {
        let desc = self;
        let expression = parse_template(&desc.expression)?
            .into_iter()
            .map(|segment| match segment {
                TemplateSegment::Literal(literal) => Ok(literal),
                TemplateSegment::Placeholder(name) => desc
                    .named_inputs
                    .iter()
                    .position(|input| input.name_in_expression == name)
                    .map(meval_variable)
                    .with_internal_context(|| {
                        format!(
                            "expression references \"{{{name}}}\" but has no such input (compiler bug: the pins are derived from the expression)"
                        )
                    }),
            })
            .collect::<Result<String>>()?;
        // Reported against what the author wrote: `expression` names its inputs by
        // index, which would mean nothing to them.
        expression
            .parse::<meval::Expr>()
            .with_context(|| format!("Failed to parse math expression \"{}\"", desc.expression))?;
        Ok(expression)
    }
}

impl Operation for OpMathExpression {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Math Expression")
    }

    fn execute(&self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let expression = self.meval_expression()?;
        let mut context = meval::Context::new();
        context.func("floor", f64::floor);
        context.func("ceil", f64::ceil);
        context.func("round", f64::round);
        for (index, input) in self.named_inputs.iter().enumerate() {
            context.var(meval_variable(index), ctx.resolve(&input.pin)?.0);
        }

        let result =
            meval::eval_str_with_context(&expression, &context).with_context(|| {
                format!("Failed to evaluate math expression \"{}\"", self.expression)
            })?;
        // Precision loss only happens here, at the f32 boundary.
        Ok(vec![Data::Value(Value::Float(FloatValue(result)))])
    }
}

/// What the input at `index` is called inside the meval expression.
///
/// A placeholder's name is free-form - `{blur amount}` is a perfectly good pin
/// label - so it is *not* what meval sees: it would have to be a legal
/// identifier, and sanitizing one into shape would let `{blur amount}` and
/// `{blur_amount}` collide onto a single variable, silently feeding one pin's
/// value to both. The position can't collide with anything.
///
/// The leading `_` is only there to make it an identifier - a bare `0` would
/// parse as a number. Nothing an author writes reaches meval, so a `{max}` cannot
/// shadow the `max` function and new built-ins can be registered without changing
/// what an existing expression means (the property
/// `140-Render Size Expression as Generic Nodes.md` set out to get from a
/// namespace prefix, which indexing now gives outright).
fn meval_variable(index: usize) -> String {
    format!("_{index}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(expression: &str, names: &[&str]) -> OpMathExpressionDesc {
        OpMathExpressionDesc {
            label: None,
            expression: expression.to_owned(),
            named_inputs: names
                .iter()
                .map(|name| MathExpressionInput {
                    name_in_expression: (*name).to_owned(),
                    pin: InputPin::new(OutputPinRef::Source(SourceIndex(0))),
                })
                .collect(),
        }
    }

    /// A name only has to be a legal *pin label*; meval never sees it. Names that
    /// would collide once sanitized into identifiers must stay distinct.
    #[test]
    fn a_name_meval_could_not_take_is_still_a_usable_input() {
        let expression = desc(
            "{blur amount} + {blur_amount} + {2fast}",
            &["blur amount", "blur_amount", "2fast"],
        )
        .meval_expression()
        .unwrap();
        assert_eq!(expression, "_0 + _1 + _2");
    }

    /// A name matching a meval built-in must not shadow it.
    #[test]
    fn a_name_cannot_capture_a_builtin() {
        let expression = desc("max({max}, 1)", &["max"])
            .meval_expression()
            .unwrap();
        assert_eq!(expression, "max(_0, 1)");
    }

    #[test]
    fn a_malformed_expression_is_rejected() {
        assert!(desc("{a} +* 2", &["a"]).meval_expression().is_err());
    }
}
