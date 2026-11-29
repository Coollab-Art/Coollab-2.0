use crate::hir_graph::{HirNode, DynOutputNode};
use crate::image::image_type_of;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Encoding, Produces, Storage, LeafType, SlotType};
use utils::Result;

/// A `size`-sized image of one `value`, stored in `encoding`, which is of the
/// value's kind: a constant texture of a direction or of numbers (a flat
/// normal map). A flat colour is `HirFlatColorImage`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirFlatImage {
    pub label: Option<String>,
    pub value: InputPin<TypedAtConstruction>,
    pub size: InputPin<DtyImageSize>,
    pub encoding: Encoding,
}

impl HirFlatImage {
    /// Errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Result<Self> {
        texture_format_of(&encoding)?;
        Ok(Self {
            label: None,
            value: InputPin::new_typed(
                "value",
                DataType::Slot(SlotType::Leaf(LeafType::storing(
                    &encoding,
                    Storage::Value,
                ))),
            )
            .with_part_accepts(slots::Accepts::of_cpu_value(encoding.kind())),
            size: InputPin::new("size"),
            encoding,
        })
    }

    fn produces(&self) -> Produces {
        Produces::Fixed(self.encoding)
    }
}

/// An image of what its encoding stores.
impl DynOutputNode for HirFlatImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(image_type_of(&self.encoding)))
    }
}

impl_ir_node!(HirFlatImage => typed, FlatImage, produces Self::produces);
