use crate::prelude::*;
use utils::ImageSize;
use values::prelude::*;

/// Evaluates ISF `WIDTH`/`HEIGHT` expressions. The values the expressions
/// reference are supplied by the caller (resolved from pins) - the evaluator
/// reads no ambient state. See `97-ImageSize Value and Conversions.md` and
/// `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug)]
pub struct RenderSizeEvaluator {
    width: Option<String>,
    height: Option<String>,
}

impl RenderSizeEvaluator {
    pub fn new(desc: &RenderSizeDesc) -> Result<Self> {
        let preprocess_expression = |raw: &str| raw.replace('$', VARIABLE_PREFIX);
        let width = desc.width.as_deref().map(preprocess_expression);
        let height = desc.height.as_deref().map(preprocess_expression);

        // Validate that expressions parse correctly at construction time.
        for expr in [&width, &height].into_iter().flatten() {
            expr.parse::<meval::Expr>()
                .map_err(|e| format!("Failed to parse ISF size expression \"{expr}\": {e}"))?;
        }

        Ok(Self { width, height })
    }

    /// `render_size` feeds `$WIDTH`/`$HEIGHT` and the fallback for a `None`
    /// dimension; `variables` supplies each `$name` already coerced to `f64`.
    pub fn evaluate(
        &self,
        render_size: Option<ImageSize>,
        variables: &[(String, f64)],
    ) -> Result<ImageSize> {
        let context = self.build_context(render_size, variables);
        let resolve_dimension = |expr: &Option<String>, fallback: Option<u32>| -> Result<u32> {
            match expr {
                Some(expr) => Ok(evaluate_expression(expr, &context)?.max(1.0) as u32),
                None => fallback.ok_or_else(|| {
                    "render-size pin missing for a None WIDTH/HEIGHT dimension (compiler bug)"
                        .into()
                }),
            }
        };
        let width = resolve_dimension(&self.width, render_size.map(|size| size.width))?;
        let height = resolve_dimension(&self.height, render_size.map(|size| size.height))?;
        Ok(ImageSize { width, height })
    }

    fn build_context(
        &self,
        render_size: Option<ImageSize>,
        variables: &[(String, f64)],
    ) -> meval::Context<'static> {
        let mut context = meval::Context::new();
        context.func("floor", f64::floor);
        context.func("ceil", f64::ceil);
        context.func("round", f64::round);
        if let Some(render_size) = render_size {
            context.var(format!("{VARIABLE_PREFIX}WIDTH"), render_size.width as f64);
            context.var(
                format!("{VARIABLE_PREFIX}HEIGHT"),
                render_size.height as f64,
            );
        }
        for (name, value) in variables {
            context.var(format!("{VARIABLE_PREFIX}{name}"), *value);
        }
        context
    }
}

/// Prefix used to avoid conflicts between ISF variable names and meval built-in functions (e.g. "max")
const VARIABLE_PREFIX: &str = "_v_";

fn evaluate_expression(expr: &str, context: &meval::Context) -> Result<f64> {
    meval::eval_str_with_context(expr, context)
        .map_err(|e| format!("Failed to evaluate ISF size expression \"{expr}\": {e}").into())
}

/// Resolved render-size expression inputs: the render size (when its pin is
/// present) and each `$name` coerced to `f64`.
pub type RenderSizeInputs = (Option<ImageSize>, Vec<(String, f64)>);

/// Resolve a `RenderSizeDesc`'s pins to the values `RenderSizeEvaluator::evaluate`
/// needs.
pub fn resolve_render_size_inputs(
    ctx: &GpuContext,
    desc: &RenderSizeDesc,
) -> Result<RenderSizeInputs> {
    let render_size = match desc.render_size {
        Some(from) => match ctx.resolve_value(from)? {
            Value::ImageSize(size) => Some(size.0),
            other => {
                return Err(format!(
                    "render-size pin fed by non-ImageSize value {other:?} (compiler bug)"
                )
                .into());
            }
        },
        None => None,
    };
    let variables = desc
        .variables
        .iter()
        .map(|variable| {
            // TODO(GPU) error if using e.g. a Vec2 as a single number in the size expression
            let value = value_as_f64(&ctx.resolve_value(variable.from)?).unwrap_or(0.0);
            Ok((variable.name_in_expression.clone(), value))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((render_size, variables))
}

/// Coerces a render-size expression variable's value to a scalar. Returns `None`
/// for types that can't be a single scalar (e.g. Color, Vec2).
pub fn value_as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Float(value) => Some(value.0 as f64),
        Value::Int(value) => Some(value.0 as f64),
        Value::Uint(value) => Some(value.0 as f64),
        Value::Enum(value) => value.as_int().map(|as_int| as_int as f64),
        Value::Bool(value) => Some(if value.0 { 1.0 } else { 0.0 }),
        Value::Event(value) => Some(if value.triggered() { 1.0 } else { 0.0 }),
        Value::Vec2(_) => None,
        Value::Vec3(_) => None,
        Value::Vec4(_) => None,
        Value::IVec2(_) => None,
        Value::IVec3(_) => None,
        Value::IVec4(_) => None,
        Value::UVec2(_) => None,
        Value::UVec3(_) => None,
        Value::UVec4(_) => None,
        Value::Mat3(_) => None,
        Value::Mat4(_) => None,
        Value::Color(_) => None,
        Value::Date(_) => None,
        Value::Time(value) => Some(value.time_in_seconds_f64()),
        Value::FrameIndex(value) => Some(value.frame_index() as f64),
        Value::String(_) => None,
        Value::Path(_) => None,
        Value::ImageSize(_) => None,
    }
}
