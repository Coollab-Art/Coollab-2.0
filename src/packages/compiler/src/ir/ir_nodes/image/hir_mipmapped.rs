use crate::hir_graph::{DynOutputNode, HirNode};
use crate::image::image_type_of;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, PinType, named_by_pin};
use runtime::operations::prelude::*;
use slots::Accepts;
use slots::{ColorLosses, Encoding, LeafType, Produces, SlotType};

/// The image in the `target` encoding with its mip chain, for the passes
/// that read it above level 0: `place_mip_chains` gives one to each such
/// image, its `target` what they accept, so a graph never places it by hand.
/// Its level 0 is converted into `target` and each smaller level filtered as
/// the type wants - a colour in linear premultiplied light (one without
/// alpha unpremultiplied), a direction averaged then renormalised, numbers
/// averaged - in one pass per level: it
/// is the reader's conversion too, none other comes before it. See
/// `240-Mipmaps Where Read.md` and `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpMipmapped)]
#[hir_node(no_default)]
pub struct HirMipmapped {
    pub label: Option<String>,
    /// Converted into its target as its chain is built.
    #[hir_node(accepts = Accepts::Any)]
    pub image: InputPin<DtyAnyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else its readers accept: an image already in one of them keeps
    /// its own encoding.
    pub also_accepted: Vec<Encoding>,
    /// How an image loses what `target` can't hold - its alpha, its
    /// `Radiance` shown as a `Color` - as its readers declare.
    pub losses: ColorLosses,
    /// The reader to warn of when it clamps a `Color` past 1 that only the
    /// image's data says it holds (`OpMipmapped::runtime_clamp_warning`).
    pub runtime_clamp_warning: Option<ClampedReading>,
    /// What it outputs, an image of what its target stores.
    #[hir_node(ir_only)]
    image_type: LeafType,
}

impl HirMipmapped {
    /// Its chain built in `target`, which its `target` pin is wired to give.
    pub fn new(target: &Encoding) -> Self {
        hir_mipmapped_with_pins!({
            label: None,
            also_accepted: Vec::new(),
            losses: ColorLosses::default(),
            runtime_clamp_warning: None,
            image_type: image_type_of(target),
        })
    }
}

impl HirMipmapped {
    /// Its target, unless what arrives may keep its own encoding.
    fn produces(&self) -> Produces {
        if self.also_accepted.is_empty() {
            named_by_pin(&self.target.name)
        } else {
            Produces::AtRuntime
        }
    }
}

impl DynOutputNode for HirMipmapped {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::Leaf(self.image_type.clone())).into()
    }
}

impl_ir_node!(boxed HirMipmapped => typed, Mipmapped, produces Self::produces);
