use crate::prelude::*;
use values::prelude::*;
use variables::prelude::*;

#[derive(Debug)]
pub struct RenderSizeEvaluator {
    width: Option<String>,
    height: Option<String>,
    variables: Vec<VariableToInject>,
    depends_on_render_size: bool,
}

impl RenderSizeEvaluator {
    pub fn new(desc: &RenderSizeDesc) -> Result<Self> {
        let preprocess_expression = |raw: &str| raw.replace('$', VARIABLE_PREFIX);
        let width = desc.width.as_deref().map(preprocess_expression);
        let height = desc.height.as_deref().map(preprocess_expression);

        // Validate that expressions parse correctly at construction time.
        if let Some(expr) = &width {
            expr.parse::<meval::Expr>()
                .map_err(|e| format!("Failed to parse ISF size expression \"{expr}\": {e}"))?;
        }
        if let Some(expr) = &height {
            expr.parse::<meval::Expr>()
                .map_err(|e| format!("Failed to parse ISF size expression \"{expr}\": {e}"))?;
        }

        Ok(Self {
            width,
            height,
            variables: desc.variables.clone(),
            depends_on_render_size: desc.depends_on_render_size,
        })
    }

    pub fn evaluate(
        &self,
        render_size: ImageSize,
        variables: &dyn VariableStore,
    ) -> Result<ImageSize> {
        let context = self.build_context(render_size, variables);

        let width = match &self.width {
            Some(expr) => evaluate_expression(expr, &context)?.max(1.0) as u32,
            None => render_size.width,
        };
        let height = match &self.height {
            Some(expr) => evaluate_expression(expr, &context)?.max(1.0) as u32,
            None => render_size.height,
        };

        Ok(ImageSize { width, height })
    }

    fn build_context(
        &self,
        render_size: ImageSize,
        variables: &dyn VariableStore,
    ) -> meval::Context<'static> {
        let mut context = meval::Context::new();
        context.func("floor", f64::floor);
        context.func("ceil", f64::ceil);
        context.func("round", f64::round);
        if self.depends_on_render_size {
            context.var(format!("{VARIABLE_PREFIX}WIDTH"), render_size.width as f64);
            context.var(
                format!("{VARIABLE_PREFIX}HEIGHT"),
                render_size.height as f64,
            );
        }
        for var in &self.variables {
            let value = variables
                .get(&var.blackboard_id)
                .and_then(|named_var| value_as_f64(&named_var.value))
                .unwrap_or(0.0); // TODO(GPU) error if eg using a vec2 as a single number in the size expression
            context.var(
                format!("{VARIABLE_PREFIX}{}", var.name_in_expression),
                value,
            );
        }
        context
    }

    pub fn depends_on_render_size(&self) -> bool {
        self.depends_on_render_size
    }

    pub fn variables(&self) -> &[VariableToInject] {
        &self.variables
    }
}

/// Prefix used to avoid conflicts between ISF variable names and meval built-in functions (e.g. "max")
const VARIABLE_PREFIX: &str = "_v_";

fn evaluate_expression(expr: &str, context: &meval::Context) -> Result<f64> {
    meval::eval_str_with_context(expr, context)
        .map_err(|e| format!("Failed to evaluate ISF size expression \"{expr}\": {e}").into())
}

/// Returns None for types that can't be represented as a single scalar (e.g. Color, Vec2).
fn value_as_f64(value: &ValueWithMetadata) -> Option<f64> {
    match value {
        ValueWithMetadata::Float(data, _) => Some(data.0 as f64),
        ValueWithMetadata::Int(data, _) => Some(data.0 as f64),
        ValueWithMetadata::Enum(data, meta) => Some(data.as_int(meta) as f64),
        ValueWithMetadata::Bool(data, _) => Some(if data.0 { 1.0 } else { 0.0 }),
        ValueWithMetadata::Event(data, _) => Some(if data.triggered() { 1.0 } else { 0.0 }),
        ValueWithMetadata::Vec2(_, _) => None,
        ValueWithMetadata::Vec4(_, _) => None,
        ValueWithMetadata::Color(_, _) => None,
        ValueWithMetadata::Date(_, _) => None,
        ValueWithMetadata::Time(data, _) => Some(data.time_in_seconds_f64()),
        ValueWithMetadata::FrameIndex(data, _) => Some(data.frame_index() as f64),
        ValueWithMetadata::String(_, _) => None,
        ValueWithMetadata::Path(_, _) => None,
    }
}
