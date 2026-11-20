use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::EditingSpec;
use slots::prelude::{IntegerValue, Value};
use utils::ImageSize;

/// A dimension outside `ImageSize`'s range is a user error at execute; the pins'
/// `min` keeps the editor from offering one in the first place.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpImageSizeFromComponents)]
pub struct DtnImageSizeFromComponents {
    pub label: Option<String>,
    pub width: InputPin<DtyInteger>,
    pub height: InputPin<DtyInteger>,
}

impl DtnImageSizeFromComponents {
    pub fn new() -> Self {
        let mut node = Self::default();
        let dimension = |pin: InputPin<DtyInteger>, default: u32| {
            pin.with_default(Value::Integer(IntegerValue(default.into())))
                .with_editing_spec(dimension_editing_spec())
        };
        node.width = dimension(node.width, ImageSize::FULL_HD.width());
        node.height = dimension(node.height, ImageSize::FULL_HD.height());
        node
    }
}

/// Reads `ImageSize`'s own bounds rather than restating them, so the editor and
/// `ImageSize::new` cannot disagree about what a valid dimension is.
pub(crate) fn dimension_editing_spec() -> EditingSpec {
    EditingSpec::of_soft_range(
        ImageSize::MIN_DIMENSION.into(),
        ImageSize::MAX_DIMENSION.into(),
    )
}

impl_ir_node!(DtnImageSizeFromComponents => DtyImageSize, ImageSizeFromComponents);
