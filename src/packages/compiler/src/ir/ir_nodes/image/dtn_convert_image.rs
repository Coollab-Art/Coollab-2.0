use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction, named_by_pin};
use runtime::operations::prelude::*;
use slots::{
    AlphaRemoval, Encoding, FitToDomain, KindConversion, MemberPath, Produces, SimpleType, SlotType,
};

/// `image` in the `target` encoding, passed through when it already is: what
/// the compiler inserts before a reader that accepts another
/// (`insert_conversions`). Fitted to a size too (`fitted`), it decodes,
/// filters in linear premultiplied light and encodes in one blit.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnConvertImage {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts. Only for a conversion that keeps the size.
    pub also_accepted: Vec<Encoding>,
    /// How an image with alpha loses it, for a `target` without: as its
    /// reader declares (`Accepts::alpha_removal`), or as a wire chose.
    pub alpha_removal: AlphaRemoval,
    /// A wire's kind conversion, per pixel (a tonemap): only where the user
    /// graph asks one, read with the image's own encoding at runtime.
    pub kind: Option<KindConversion>,
    /// A wire's domain fit, per pixel.
    pub domain: Option<FitToDomain>,
    /// What its image is: what it received, or, through a wire's
    /// conversion, what the input it feeds reads. Only the encoding is
    /// converted at runtime; the type is the IR's.
    pub output_type: SimpleType,
    #[data_node(pin_in = "target_size")]
    pub(crate) fitted: Option<Fitting>,
}

/// The size a converted image is fitted to, and how
/// (`DtnConvertImage::fitted`).
#[derive(Debug, Clone)]
pub(crate) struct Fitting {
    pub(crate) target_size: InputPin<DtyImageSize>,
    pub(crate) behaviour: ResizeBehaviour,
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
            fitted: Some(Fitting {
                target_size: size,
                behaviour: fit,
            }),
            ..Self::default()
        }
    }
}

impl Default for DtnConvertImage {
    fn default() -> Self {
        dtn_convert_image_with_pins!({
            label: None,
            also_accepted: Vec::new(),
            alpha_removal: AlphaRemoval::default(),
            kind: None,
            domain: None,
            output_type: SimpleType::IMAGE,
            fitted: None,
        })
    }
}

impl DtnConvertImage {
    /// Its target, unless what arrives may pass through as another.
    fn produces(&self) -> Produces {
        match self.also_accepted.is_empty() {
            true => named_by_pin(&self.target.name),
            false => Produces::AtRuntime,
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.data_type())
                .with_produces(vec![(MemberPath::root(), self.produces())]),
        ]
    }
}

impl IntoIrNode for DtnConvertImage {
    fn into_node(self) -> IrNode {
        IrNode::ConvertImage(Box::new(self))
    }
}

/// Erased: the image's type is `output_type`.
impl DynOutputNode for DtnConvertImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(self.output_type.clone()))
    }
}

impl TypedDataNode for DtnConvertImage {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
