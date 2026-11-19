use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Encoding, Produces, Shape, SimpleType, SlotType};
use utils::Result;

/// A `size`-sized image of one `value`, stored in `encoding`, which is of the
/// value's kind: a constant texture of a direction or of numbers (a flat
/// normal map). A flat colour is `DtnFlatColorImage`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnFlatImage {
    pub label: Option<String>,
    pub value: InputPin<TypedAtConstruction>,
    pub size: InputPin<DtyImageSize>,
    pub encoding: Encoding,
}

impl DtnFlatImage {
    /// Errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Result<Self> {
        texture_format_of(&encoding)?;
        Ok(Self {
            label: None,
            value: InputPin::new_typed(
                "value",
                DataType::Slot(SlotType::Simple(SimpleType::storing(
                    &encoding,
                    Shape::Single,
                ))),
            ),
            size: InputPin::new("size"),
            encoding,
        })
    }

    fn produces(&self) -> Produces {
        Produces::Fixed(self.encoding)
    }
}

// TODO(Slots) an `Image` of the encoding's kind, once the IR's image pins
// carry their element's kind: until then every image is a `DtyImage`, and
// what reads it checks the kind against the encoding its data carries.
impl_ir_node!(DtnFlatImage => DtyImage, FlatImage, produces Self::produces);
