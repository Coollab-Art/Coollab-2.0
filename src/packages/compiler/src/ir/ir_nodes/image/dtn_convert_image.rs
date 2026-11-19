use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use slots::{AlphaRemoval, Encoding};

/// `image` in the `target` encoding, passed through when it already is: what
/// the compiler inserts before a reader that accepts another
/// (`insert_conversions`). Fitted to a size too (`fitted`), it decodes,
/// filters in linear premultiplied light and encodes in one blit.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpConvertImage)]
pub struct DtnConvertImage {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts. Only for a conversion that keeps the size.
    pub also_accepted: Vec<Encoding>,
    /// How an image with alpha loses it, for a `target` without: as its
    /// reader declares (`Accepts::alpha_removal`).
    pub alpha_removal: AlphaRemoval,
    pub(crate) target_size: Option<InputPin<DtyImageSize>>,
    pub(crate) fit: Option<ResizeBehaviour>,
}

impl DtnConvertImage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Converts to `target` and fits to `target_size` as `fit` says, in one
    /// op: only a conversion when the image already has that size.
    pub fn fitted(target_size: OutputPin<DtyImageSize>, fit: ResizeBehaviour) -> Self {
        let mut size = InputPin::new("target_size");
        size.connect(target_size);
        Self {
            target_size: Some(size),
            fit: Some(fit),
            ..Self::default()
        }
    }
}

impl_ir_node!(boxed DtnConvertImage => DtyImage, ConvertImage);
