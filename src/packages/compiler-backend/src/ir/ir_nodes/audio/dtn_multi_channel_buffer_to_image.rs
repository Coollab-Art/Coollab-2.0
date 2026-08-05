use crate::ir::{DataNode, InputPin, impl_ir_node};
use runtime::operations::prelude::*;

/// Uploads a multi-channel buffer (e.g. audio) to a texture so it can bind as an
/// image. The buffer-to-texture layout lives in the runtime op. See `56-ISF Audio.md`
/// and `111-Audio as Image Node.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnMultiChannelBufferToImage {
    pub label: Option<String>,
    pub buffer: InputPin<DtyMultiChannelBuffer>,
}

impl_ir_node!(DtnMultiChannelBufferToImage => Image, MultiChannelBufferToImage);
