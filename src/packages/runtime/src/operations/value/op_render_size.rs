use crate::prelude::*;
use values::prelude::*;

/// ISF render size with math expressions for width and/or height.
/// Expressions use ISF convention: `$WIDTH`, `$HEIGHT`, `$inputVarName`.
/// (cf the ISF spec for more details)
///
/// The values the expressions reference flow in through pins, resolved on
/// reference - the op reads no ambient render-size/variable state. See
/// `97-ImageSize Value and Conversions.md`.
#[derive(Debug, Clone)]
pub struct RenderSizeDesc {
    /// Raw ISF expression with $ (e.g. "floor($WIDTH/2.0)"). None = use the `render_size` pin's width.
    pub width: Option<String>,
    /// Raw ISF expression with $ (e.g. "floor($HEIGHT/2.0)"). None = use the `render_size` pin's height.
    pub height: Option<String>,
    /// Feeds `$WIDTH`/`$HEIGHT`. `Some` iff an expression references them, or a
    /// dimension is `None` (None means "use this render size for that dimension").
    pub render_size: Option<OutputPinRef>,
    /// One pin per `$name` referenced in an expression, keyed by that name.
    pub named_inputs: Vec<RenderSizeInput>,
}

/// A `$name` referenced in a render-size expression, fed by a pin.
#[derive(Debug, Clone)]
pub struct RenderSizeInput {
    /// Name used in the ISF expression (e.g. "blurAmount" from `$blurAmount`).
    pub name_in_expression: String,
    pub from: OutputPinRef,
}

impl RenderSizeDesc {
    /// Every pin this expression reads: the render-size pin (if any) then each named-input pin.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.render_size
            .iter()
            .copied()
            .chain(self.named_inputs.iter().map(|input| input.from))
            .collect()
    }
}

/// Evaluates an ISF render-size expression (`$WIDTH/2`, etc.) to an `ImageSize`
/// each frame. The render size and referenced values flow in through pins (a
/// pure op); convert to `Vec2` via an `IrnConvert` node where a float is wanted.
#[derive(Debug, Clone)]
pub struct OpRenderSizeDesc {
    pub label: Option<String>,
    pub render_size: RenderSizeDesc,
}

impl OpRenderSizeDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.render_size.inputs()
    }
}

#[derive(Debug)]
pub struct OpRenderSize {
    desc: OpRenderSizeDesc,
    evaluator: RenderSizeEvaluator,
}

impl OpRenderSize {
    pub fn new(desc: &OpRenderSizeDesc) -> Result<Self> {
        Ok(Self {
            desc: desc.clone(),
            evaluator: RenderSizeEvaluator::new(&desc.render_size)?,
        })
    }
}

impl Operation for OpRenderSize {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("RenderSize")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let (render_size, named_inputs) = resolve_render_size_inputs(ctx, &self.desc.render_size)?;
        let size = self.evaluator.evaluate(render_size, &named_inputs)?;
        Ok(vec![Data::Value(Value::ImageSize(ImageSizeValue(size)))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}

/// Evaluates ISF `WIDTH`/`HEIGHT` expressions. The values the expressions
/// reference are supplied by the caller (resolved from pins) - the evaluator
/// reads no ambient state. See `97-ImageSize Value and Conversions.md` and
/// `98-Pure Operations and Derived Versioning.md`.
#[derive(Debug)]
struct RenderSizeEvaluator {
    width: Option<String>,
    height: Option<String>,
}

impl RenderSizeEvaluator {
    fn new(desc: &RenderSizeDesc) -> Result<Self> {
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
    /// dimension; `named_inputs` supplies each `$name` already coerced to `f64`.
    fn evaluate(
        &self,
        render_size: Option<ImageSize>,
        named_inputs: &[(String, f64)],
    ) -> Result<ImageSize> {
        let context = self.build_context(render_size, named_inputs);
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
        named_inputs: &[(String, f64)],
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
        for (name, value) in named_inputs {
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
type RenderSizeInputs = (Option<ImageSize>, Vec<(String, f64)>);

/// Resolve a `RenderSizeDesc`'s pins to the values `RenderSizeEvaluator::evaluate`
/// needs.
fn resolve_render_size_inputs(ctx: &GpuContext, desc: &RenderSizeDesc) -> Result<RenderSizeInputs> {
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
    let named_inputs = desc
        .named_inputs
        .iter()
        .map(|input| {
            let name = &input.name_in_expression;
            // A size expression only does arithmetic on single numbers, so a
            // `$name` fed anything else is an error, not a silent zero.
            let as_f64 = value_as_f64(&ctx.resolve_value(input.from)?)
                .map_err(|why| format!("Size expression input \"${name}\": {why}."))?;
            Ok((name.clone(), as_f64))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((render_size, named_inputs))
}
