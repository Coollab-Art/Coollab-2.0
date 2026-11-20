use crate::data_graph::{DataNode, DynOutputNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, named_by_pin};
use runtime::operations::prelude::*;
use slots::{AlphaRemoval, BoundReading, Encoding, Produces, Shape, SimpleType, SlotType};

/// The image in the `target` encoding with its mip chain, for the passes
/// that read it above level 0: `place_mip_chains` gives one to each such
/// image, its `target` what they accept, so a graph never places it by hand.
/// Its level 0 is converted into `target` and each smaller level filtered as
/// the type wants - a colour in linear premultiplied light (one without
/// alpha unpremultiplied), a direction averaged then renormalised, numbers
/// averaged - in one pass per level: it
/// is the reader's conversion too, none other comes before it. See
/// `240-Mipmaps Where Read.md` and `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpMipmapped)]
#[data_node(no_default)]
pub struct DtnMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyAnyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else its readers accept: an image already in one of them keeps
    /// its own encoding.
    pub also_accepted: Vec<Encoding>,
    /// How an image with alpha loses it, for a `target` without: as its
    /// readers declare (`Accepts::alpha_removal`).
    pub alpha_removal: AlphaRemoval,
    /// How its level 0 is read on the way (light shown as a display colour),
    /// with the image's own encoding at runtime.
    pub reading: BoundReading,
    /// What it outputs, an image of what its target stores.
    #[data_node(ir_only)]
    image_type: SimpleType,
}

impl DtnMipmapped {
    /// Its chain built in `target`, which its `target` pin is wired to give.
    pub fn new(target: &Encoding) -> Self {
        dtn_mipmapped_with_pins!({
            label: None,
            also_accepted: Vec::new(),
            alpha_removal: AlphaRemoval::default(),
            reading: BoundReading::default(),
            image_type: SimpleType::storing(target, Shape::Image),
        })
    }
}

impl DtnMipmapped {
    /// Its target, unless what arrives may keep its own encoding.
    fn produces(&self) -> Produces {
        match self.also_accepted.is_empty() {
            true => named_by_pin(&self.target.name),
            false => Produces::AtRuntime,
        }
    }
}

impl DynOutputNode for DtnMipmapped {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(self.image_type.clone()))
    }
}

impl_ir_node!(boxed DtnMipmapped => typed, Mipmapped, produces Self::produces);
