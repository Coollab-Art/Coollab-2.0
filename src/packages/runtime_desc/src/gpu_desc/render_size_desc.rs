use variables::prelude::VariableId;

/// ISF render size with math expressions for width and/or height.
/// Expressions use ISF convention: `$WIDTH`, `$HEIGHT`, `$inputVarName`.
/// (cf the ISF spec for more details)
/// Descriptors store the raw expressions with `$`; preprocessing happens at runtime instantiation.
#[derive(Debug, Clone)]
pub struct RenderSizeDesc {
    /// Raw ISF expression with $ (e.g. "floor($WIDTH/2.0)"). None = use render_size.width
    pub width: Option<String>,
    /// Raw ISF expression with $ (e.g. "floor($HEIGHT/2.0)"). None = use render_size.height
    pub height: Option<String>,
    /// Does not include WIDTH/HEIGHT (those are tracked via `depends_on_render_size`).
    pub variables: Vec<VariableToInject>,
    /// True if $WIDTH or $HEIGHT appears in any expression, or if an expression is None
    /// (because None means "use render_size directly for that dimension").
    pub depends_on_render_size: bool,
}

/// A variable referenced in a render size expression.
#[derive(Debug, Clone)]
pub struct VariableToInject {
    /// Name used in the ISF expression (e.g. "blurAmount" from `$blurAmount`).
    /// This is the ISF NAME, same as what appears in the shader code.
    pub name_in_expression: String,
    /// ID used to look up the variable's value in the blackboard.
    pub blackboard_id: VariableId,
}

impl RenderSizeDesc {
    pub fn from_global_render_size() -> Self {
        Self {
            width: None,
            height: None,
            variables: Vec::new(),
            depends_on_render_size: true,
        }
    }
}
