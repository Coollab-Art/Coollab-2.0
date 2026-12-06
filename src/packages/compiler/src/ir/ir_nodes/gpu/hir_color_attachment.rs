use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, same_as_pin};
use runtime::operations::prelude::*;
use slots::AcceptedEncodings;
use slots::{Format, ProducedEncoding};

/// A color attachment that binds an image and an optional clear color (no clear
/// color -> the pass loads/preserves the incoming image).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpColorAttachment)]
pub struct HirColorAttachment {
    pub label: Option<String>,
    /// Rendered into in whatever encoding it holds.
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    /// Absent, the pass loads/preserves the incoming image instead of clearing.
    #[hir_node(cpu_value_encodings)]
    pub(crate) clear_color: Option<InputPin<DtyColor>>,
}

impl HirColorAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// The pass renders into its image, in its encoding.
    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        (same_as_pin(&self.image.name), None)
    }
}

impl_ir_node!(HirColorAttachment => DtyColorAttachment, ColorAttachment, produces Self::produces);
