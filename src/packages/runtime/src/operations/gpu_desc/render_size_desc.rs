use crate::operations::prelude::*;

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
    pub variables: Vec<RenderSizeVariable>,
}

/// A variable referenced in a render-size expression, fed by a pin.
#[derive(Debug, Clone)]
pub struct RenderSizeVariable {
    /// Name used in the ISF expression (e.g. "blurAmount" from `$blurAmount`).
    pub name_in_expression: String,
    pub from: OutputPinRef,
}

impl RenderSizeDesc {
    /// Every pin this expression reads: the render-size pin (if any) then each variable pin.
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        self.render_size
            .iter()
            .copied()
            .chain(self.variables.iter().map(|variable| variable.from))
            .collect()
    }
}
