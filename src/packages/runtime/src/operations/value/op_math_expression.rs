use crate::operations::text::{TemplateSegment, parse_template};
use crate::prelude::*;
use values::prelude::*;

/// Evaluates a math expression to a single float. The expression references its
/// inputs by `{name}` placeholder (`floor({width}/2.0)`).
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone)]
pub struct OpMathExpressionDesc {
    pub label: Option<String>,
    /// Raw expression, placeholders included (e.g. `"floor({width}/2.0)"`).
    pub expression: String,
    /// One entry per distinct `{name}` the expression references.
    pub named_inputs: Vec<MathExpressionInput>,
}

/// A `{name}` referenced in an expression, fed by a pin.
#[derive(Debug, Clone)]
pub struct MathExpressionInput {
    /// Name used in the expression (e.g. "blurAmount" from `{blurAmount}`).
    pub name_in_expression: String,
    pub from: OutputPinRef,
}

impl OpMathExpressionDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.named_inputs.iter().map(|input| input.from).collect()
    }
}

#[derive(Debug)]
pub struct OpMathExpression {
    desc: OpMathExpressionDesc,
    /// `desc.expression` with every `{name}` rewritten to `meval_variable` of the
    /// input feeding it, parse-checked once here rather than every frame.
    expression: String,
}

impl OpMathExpression {
    pub fn new(desc: &OpMathExpressionDesc) -> Result<Self> {
        let expression = parse_template(&desc.expression)?
            .into_iter()
            .map(|segment| match segment {
                TemplateSegment::Literal(literal) => Ok(literal),
                TemplateSegment::Placeholder(name) => desc
                    .named_inputs
                    .iter()
                    .position(|input| input.name_in_expression == name)
                    .map(meval_variable)
                    .ok_or_else(|| {
                        format!(
                            "expression references \"{{{name}}}\" but has no such input (compiler bug: the pins are derived from the expression)"
                        )
                        .into()
                    }),
            })
            .collect::<Result<String>>()?;
        // Reported against what the author wrote: `expression` names its inputs by
        // index, which would mean nothing to them.
        expression.parse::<meval::Expr>().map_err(|e| {
            format!(
                "Failed to parse math expression \"{}\": {e}",
                desc.expression
            )
        })?;
        Ok(Self {
            desc: desc.clone(),
            expression,
        })
    }
}

impl Operation for OpMathExpression {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("Math Expression")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let mut context = meval::Context::new();
        context.func("floor", f64::floor);
        context.func("ceil", f64::ceil);
        context.func("round", f64::round);
        for (index, input) in self.desc.named_inputs.iter().enumerate() {
            let value = ctx.resolve_value(input.from)?;
            let Value::Float(float) = &value else {
                return Err(format!(
                    "expression input \"{{{}}}\" fed a {:?} (compiler bug: the pin is Float-typed, so a convert should have been inserted)",
                    input.name_in_expression,
                    DataType::of_value(&value)
                )
                .into());
            };
            context.var(meval_variable(index), float.0 as f64);
        }

        let result = meval::eval_str_with_context(&self.expression, &context).map_err(|e| {
            format!(
                "Failed to evaluate math expression \"{}\": {e}",
                self.desc.expression
            )
        })?;
        // Precision loss only happens here, at the f32 boundary.
        Ok(vec![Data::Value(Value::Float(FloatValue(result as f32)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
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
                    from: OutputPinRef::Source(SourceIndex(0)),
                })
                .collect(),
        }
    }

    /// A name only has to be a legal *pin label*; meval never sees it. Names that
    /// would collide once sanitized into identifiers must stay distinct.
    #[test]
    fn a_name_meval_could_not_take_is_still_a_usable_input() {
        let op = OpMathExpression::new(&desc(
            "{blur amount} + {blur_amount} + {2fast}",
            &["blur amount", "blur_amount", "2fast"],
        ))
        .unwrap();
        assert_eq!(op.expression, "_0 + _1 + _2");
    }

    /// A name matching a meval built-in must not shadow it.
    #[test]
    fn a_name_cannot_capture_a_builtin() {
        let op = OpMathExpression::new(&desc("max({max}, 1)", &["max"])).unwrap();
        assert_eq!(op.expression, "max(_0, 1)");
    }

    #[test]
    fn a_malformed_expression_is_rejected_at_construction() {
        assert!(OpMathExpression::new(&desc("{a} +* 2", &["a"])).is_err());
    }
}
