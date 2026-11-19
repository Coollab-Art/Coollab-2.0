use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// The image with its mip chain, for the passes that read it above level 0:
/// `place_mip_chains` gives one to each such image, so a graph never places
/// it by hand. A colour's levels are filtered in linear premultiplied light,
/// like a resize (`254-Encodings as Contracts.md`), a data image's as stored.
/// See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpMipmapped)]
#[data_node(no_default)]
pub struct DtnMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub filtering: MipFiltering,
}

impl DtnMipmapped {
    pub fn new(filtering: MipFiltering) -> Self {
        dtn_mipmapped_with_pins!({ label: None, filtering })
    }
}

impl_ir_node!(boxed DtnMipmapped => DtyImage, Mipmapped);
