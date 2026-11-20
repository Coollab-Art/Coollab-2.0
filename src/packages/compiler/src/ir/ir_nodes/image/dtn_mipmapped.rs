use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, named_by_pin};
use runtime::operations::prelude::*;
use slots::{AlphaRemoval, BoundReading, Encoding, Produces};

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
pub struct DtnMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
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
}

impl DtnMipmapped {
    pub fn new() -> Self {
        Self::default()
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

impl_ir_node!(boxed DtnMipmapped => DtyImage, Mipmapped, produces Self::produces);
