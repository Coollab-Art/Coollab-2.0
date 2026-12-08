use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, CodeEncoding, RadianceToColor};

/// The flags converting the texels of an image whose encoding is known only at runtime into `to`
/// (`OpConversionFlags`): what a shader reading it as a function converts what it samples by.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpConversionFlags, no_default)]
pub struct HirConversionFlags {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    /// The `ColorSpace` option `to`'s space is, where known only at runtime.
    pub space: Option<InputPin<DtyEnum>>,
    pub to: CodeEncoding,
    pub filtering: FlagsFiltering,
    pub radiance_to_color: RadianceToColor,
}

impl HirConversionFlags {
    pub fn new(
        to: CodeEncoding,
        filtering: FlagsFiltering,
        radiance_to_color: RadianceToColor,
    ) -> Self {
        hir_conversion_flags_with_pins!({
            label: None,
            to,
            filtering,
            radiance_to_color,
        })
    }
}

impl_ir_node!(HirConversionFlags => DtyIntVector2, ConversionFlags);
