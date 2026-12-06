use crate::hir_graph::{DataOutputNode, HirNode};
use crate::image::image_type_of;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Form, Format, LeafType, ProducedEncoding, SlotType, Stored};
use utils::Result;

/// A `size`-sized image of one `value`, stored as `stored`, which is of the
/// value's ValueType: a constant texture of a direction or of numbers (a flat
/// normal map). A flat colour is `HirFlatColorImage`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirFlatImage {
    pub label: Option<String>,
    pub value: InputPin<TypedAtConstruction>,
    pub size: InputPin<DtyImageSize>,
    pub stored: Stored,
}

impl HirFlatImage {
    /// Errs for data no texture stores.
    pub fn new(stored: Stored) -> Result<Self> {
        texture_format_of(stored.value_type(), &stored.format())?;
        let encoding = stored.encoding();
        Ok(Self {
            label: None,
            value: InputPin::new_typed(
                "value",
                DataType::Slot(SlotType::Leaf(LeafType::holding(&encoding, Form::Value))),
            )
            .with_part_accepts(slots::AcceptedEncodings::of_cpu_value(
                encoding.value_type(),
            )),
            size: InputPin::new("size"),
            stored,
        })
    }

    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        (
            ProducedEncoding::Fixed(self.stored.encoding()),
            Some(self.stored.format()),
        )
    }
}

/// An image of what its encoding stores.
impl DataOutputNode for HirFlatImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(image_type_of(&self.stored.encoding())))
    }
}

impl_ir_node!(HirFlatImage => typed, FlatImage, produces Self::produces);
