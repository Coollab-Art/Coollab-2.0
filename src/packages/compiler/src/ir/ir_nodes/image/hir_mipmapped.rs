use crate::hir_graph::{DataOutputNode, HirNode};
use crate::image::image_data_type_storing;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, named_by_pin};
use runtime::operations::prelude::*;
use slots::{AcceptedAsItIs, AcceptedEncodings};
use slots::{ColorLosses, LeafType, ProducedEncoding, SlotType, Stored};

/// The image stored as `target` with its mip chain, for the passes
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
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    /// `None` for the image's own storage, for a reader taking it as it is ([`Self::as_stored`]).
    pub(crate) target: Option<InputPin<DtyImageStorage>>,
    /// What else its readers accept as it is: an image already so keeps its
    /// own encoding and format.
    pub also_accepted: Option<AcceptedAsItIs>,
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
    pub fn new(target: &Stored) -> Self {
        hir_mipmapped_with_pins!({
            label: None,
            also_accepted: None,
            losses: ColorLosses::default(),
            runtime_clamp_warning: None,
            image_type: image_data_type_storing(&target.encoding()),
        })
        .with_target()
    }

    /// Its chain built in the storage of the image of `image_type` it is given, known only at
    /// runtime: for a reader converting its texels by flags read then.
    pub fn as_stored(image_type: LeafType) -> Self {
        hir_mipmapped_with_pins!({
            label: None,
            also_accepted: None,
            losses: ColorLosses::default(),
            runtime_clamp_warning: None,
            image_type,
        })
    }

    fn with_target(mut self) -> Self {
        self.target = Some(InputPin::new("target"));
        self
    }

    /// Its `target` pin, wired to give the storage its chain is built in; `None` for one built in
    /// its image's own.
    pub fn target_mut(&mut self) -> Option<&mut InputPin<DtyImageStorage>> {
        self.target.as_mut()
    }
}

impl HirMipmapped {
    /// Its target, unless what arrives may keep its own encoding.
    fn produces(&self) -> ProducedEncoding {
        match &self.target {
            Some(target) if self.also_accepted.is_none() => named_by_pin(&target.name),
            Some(_) | None => ProducedEncoding::AtRuntime,
        }
    }
}

impl DataOutputNode for HirMipmapped {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.image_type.clone()))
    }
}

impl_ir_node!(boxed HirMipmapped => typed, Mipmapped, produces Self::produces);
