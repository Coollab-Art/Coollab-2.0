use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::{ConnectInto, InputPin};
use runtime::operations::prelude::*;

/// The join of how its `Color` images are stored (`slots::Stored::join`),
/// known only at runtime: what a pass rendering from all of them renders
/// into. An output declaring the same join to its caller is
/// `slots::ProducedEncoding::Join`, which the compiler resolves when how every
/// image is stored is known.
#[derive(Debug, Clone, Default, HirNode)]
#[hir_node(op = OpJoinImageEncodings)]
pub struct HirJoinImageEncodings {
    pub label: Option<String>,
    pub(crate) images: Vec<InputPin<DtyColorImage>>,
}

impl HirJoinImageEncodings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Joins `image`'s encoding too (pin named `image_N`, N its position).
    pub fn add_image<P: ConnectInto<DtyColorImage>>(&mut self, image: P) -> P::Output {
        // It joins the encodings that arrive, whichever they are.
        let mut pin = InputPin::new_accepting(
            format!("image_{}", self.images.len()),
            slots::AcceptedEncodings::Any,
        );
        let result = pin.connect(image);
        self.images.push(pin);
        result
    }
}

impl_ir_node!(HirJoinImageEncodings => DtyImageEncoding, JoinImageEncodings);
