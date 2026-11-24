use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{ConnectInto, InputPin, connected_pin};
use runtime::operations::prelude::*;

/// The join of its `Color` images' encodings (`slots::Encoding::join`),
/// known only at runtime: what a pass rendering from all of them renders
/// into, through its pipeline's target (`add_color_target_of_encoding`) and
/// its attachment (`DtnInitialColorAttachment::encoded_by`). An output
/// declaring the same join to its caller is `slots::Produces::Join`, which
/// the compiler resolves when every image's encoding is known.
#[derive(Debug, Clone, Default, DataNode)]
#[data_node(op = OpJoinImageEncodings)]
pub struct DtnJoinImageEncodings {
    pub label: Option<String>,
    pub(crate) images: Vec<InputPin<DtyAnyImage>>,
}

impl DtnJoinImageEncodings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Joins `image`'s encoding too (pin named `image_N`, N its position).
    pub fn add_image<P: ConnectInto<DtyAnyImage>>(&mut self, image: P) -> P::Output {
        let (pin, result) = connected_pin(format!("image_{}", self.images.len()), image);
        self.images.push(pin);
        result
    }
}

impl_ir_node!(DtnJoinImageEncodings => DtyImageEncoding, JoinImageEncodings);
