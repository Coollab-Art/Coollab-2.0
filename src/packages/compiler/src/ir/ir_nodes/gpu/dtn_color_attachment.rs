use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, same_as_pin};
use runtime::operations::prelude::*;
use slots::Produces;

/// A color attachment that binds an image and an optional clear color (no clear
/// color -> the pass loads/preserves the incoming image).
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpColorAttachment)]
pub struct DtnColorAttachment {
    pub label: Option<String>,
    /// Rendered into in whatever encoding it holds.
    #[data_node(accepts = ::slots::Accepts::any())]
    pub image: InputPin<DtyAnyImage>,
    /// Absent, the pass loads/preserves the incoming image instead of clearing.
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Color))]
    pub(crate) clear_color: Option<InputPin<DtyColor>>,
}

impl DtnColorAttachment {
    pub fn new() -> Self {
        Self::default()
    }

    /// The pass renders into its image, in its encoding.
    fn produces(&self) -> Produces {
        same_as_pin(&self.image.name)
    }
}

impl_ir_node!(DtnColorAttachment => DtyColorAttachment, ColorAttachment, produces Self::produces);
