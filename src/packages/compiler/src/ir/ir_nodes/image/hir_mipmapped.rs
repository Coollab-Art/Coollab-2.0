use crate::encodings::ImageConversion;
use crate::hir_graph::{DataOutputNode, HirNode};
use crate::image::image_data_type_storing;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin, connected_pin, named_by_pin};
use runtime::operations::prelude::*;
use slots::{AcceptedAsItIs, AcceptedEncodings};
use slots::{ColorLosses, LeafType, ProducedEncoding, SlotType};

/// The image with its mip chain, for the passes that read it above level 0: `place_mip_chains`
/// gives one to each such image, so a graph never places it by hand. The chain is built in what
/// those passes accept (`conversion`), level 0 converted on the way, or in the image's own storage
/// for passes taking any. Each smaller level is filtered as the type wants - a colour in linear
/// premultiplied light (one without alpha unpremultiplied), a direction averaged then
/// renormalised, numbers averaged - in one pass per level: it is the reader's conversion too,
/// none other comes before it. See `240-Mipmaps Where Read.md` and
/// `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirMipmapped {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    /// `None` for a chain built in the image's own storage ([`Self::in_own_storage`]).
    #[hir_node(pin_in = "target")]
    pub(crate) conversion: Option<ChainConversion>,
    /// The reader to warn of when it clamps a `Color` past 1 that only the
    /// image's data says it holds (`OpMipmapped::runtime_clamp_warning`).
    pub runtime_clamp_warning: Option<ClampedReading>,
    /// What it outputs, an image of what its chain stores.
    #[hir_node(ir_only)]
    image_type: LeafType,
}

/// What a chain is built in, its image converted on the way (`HirMipmapped::conversion`).
#[derive(Debug, Clone)]
pub(crate) struct ChainConversion {
    pub(crate) target: InputPin<DtyImageStorage>,
    /// What else its readers accept as it is: an image already so keeps its
    /// own encoding and format.
    pub(crate) also_accepted: Option<AcceptedAsItIs>,
    /// How an image loses what `target` can't hold - its alpha, its
    /// `Radiance` shown as a `Color` - as its readers declare.
    pub(crate) losses: ColorLosses,
}

impl HirMipmapped {
    /// Its chain built as `conversion` says, in its target, which `target` gives.
    pub(crate) fn new(conversion: &ImageConversion, target: OutputPin<DtyImageStorage>) -> Self {
        let (target, ()) = connected_pin("target", target);
        hir_mipmapped_with_pins!({
            label: None,
            conversion: Some(ChainConversion {
                target,
                also_accepted: conversion.also_accepted.clone(),
                losses: conversion.losses,
            }),
            runtime_clamp_warning: None,
            image_type: image_data_type_storing(&conversion.target.encoding()),
        })
    }

    /// Its chain built in the storage of the image of `image_type` it is given, which only the
    /// runtime knows: for readers converting its texels by flags read then.
    pub fn in_own_storage(image_type: LeafType) -> Self {
        hir_mipmapped_with_pins!({
            label: None,
            conversion: None,
            runtime_clamp_warning: None,
            image_type,
        })
    }
}

impl HirMipmapped {
    /// Its target, unless what arrives may keep its own encoding.
    fn produces(&self) -> ProducedEncoding {
        match &self.conversion {
            Some(conversion) if conversion.also_accepted.is_none() => {
                named_by_pin(&conversion.target.name)
            }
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
