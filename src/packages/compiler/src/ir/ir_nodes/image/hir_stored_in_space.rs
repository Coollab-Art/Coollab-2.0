use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{CodeEncoding, Format};

/// How an image of colours in `encoding`, a space known only at runtime, is stored in `format`:
/// in the space of the `ColorSpace` option `space` holds (`OpStoredInSpace`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpStoredInSpace, no_default)]
pub struct HirStoredInSpace {
    pub label: Option<String>,
    pub space: InputPin<DtyEnum>,
    pub encoding: CodeEncoding,
    pub format: Format,
}

impl HirStoredInSpace {
    pub fn new(encoding: CodeEncoding, format: Format) -> Self {
        hir_stored_in_space_with_pins!({
            label: None,
            encoding,
            format,
        })
    }
}

impl_ir_node!(HirStoredInSpace => DtyImageStorage, StoredInSpace);
