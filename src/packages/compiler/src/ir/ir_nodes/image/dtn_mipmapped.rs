use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// The image with its mip chain, for the passes that read it above level 0:
/// `place_mip_chains` gives one to each such image, so a graph never places
/// it by hand. See `240-Mipmaps Where Read.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpMipmapped)]
pub struct DtnMipmapped {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
}

impl DtnMipmapped {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnMipmapped => DtyImage, Mipmapped);
