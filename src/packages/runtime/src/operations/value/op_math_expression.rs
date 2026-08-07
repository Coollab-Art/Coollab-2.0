use crate::prelude::*;
use values::prelude::*;

/// Evaluates a math expression to a single float. The expression
/// references its inputs by name with a `$` prefix (`floor($width/2.0)`).
/// See `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug, Clone)]
pub struct OpMathExpressionDesc {
    pub label: Option<String>,
    /// Raw expression, `$`-prefixed names included (e.g. `"floor($width/2.0)"`).
    pub expression: String,
    /// One entry per `$name` the expression references.
    pub named_inputs: Vec<MathExpressionInput>,
}

/// A `$name` referenced in an expression, fed by a pin.
#[derive(Debug, Clone)]
pub struct MathExpressionInput {
    /// Name used in the expression (e.g. "blurAmount" from `$blurAmount`).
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
    /// `desc.expression` with `$` rewritten to `VARIABLE_PREFIX`, parse-checked
    /// once here rather than every frame.
    expression: String,
}

impl OpMathExpression {
    pub fn new(desc: &OpMathExpressionDesc) -> Result<Self> {
        let expression = desc.expression.replace('$', VARIABLE_PREFIX);
        expression
            .parse::<meval::Expr>()
            .map_err(|e| format!("Failed to parse math expression \"{expression}\": {e}"))?;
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
        for input in &self.desc.named_inputs {
            let value = ctx.resolve_value(input.from)?;
            let Value::Float(float) = &value else {
                return Err(format!(
                    "expression input \"${}\" fed a {:?} (compiler bug: the pin is Float-typed, so a convert should have been inserted)",
                    input.name_in_expression,
                    DataType::of_value(&value)
                )
                .into());
            };
            context.var(
                format!("{VARIABLE_PREFIX}{}", input.name_in_expression),
                float.0 as f64,
            );
        }

        let result = meval::eval_str_with_context(&self.expression, &context).map_err(|e| {
            format!(
                "Failed to evaluate math expression \"{}\": {e}",
                self.expression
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

/// Prefix that keeps an input's name from colliding with a meval built-in
/// (a `$max` would otherwise shadow the `max` function). It also means we can
/// register new built-ins without ever changing what an existing expression
/// means - every author-supplied name lives in this namespace, none of ours do.
/// That is what lets this node be generic despite ISF depending on it; see
/// `140-Render Size Expression as Generic Nodes.md`.
const VARIABLE_PREFIX: &str = "_v_";
