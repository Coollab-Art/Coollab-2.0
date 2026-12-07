use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedEncodings, Dilation, Held, ProducedEncoding, ResolutionSource, SampleType, SlotId,
    StorageFormats, StorageRequirement, Stored,
};
use utils::{Result, internal_error};

/// The name of the pin a [`HirAsImage`] taking its resolution from an input reads it from.
const RESOLUTION: &str = "resolution";
/// The name of the pin a [`HirAsImage`] taking its dilation from an input reads it from.
const DILATION: &str = "dilation";

/// What is wired into `image`, as an image: an image passed on as it is, a ValueFunction baked
/// into one as the pin's storage requirement says (`insert_bakes`). Where data is read through no
/// input of a HirNode of its own - a graph's image output, the root's, a particle rule's function
/// needing the fragment stage, an input of a composite whose bake takes its resolution or its
/// dilation from another of its inputs, gone once it expands (Image Pixels' resolution) - it says
/// that the function is stored there, and how. Lowers to nothing.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirAsImage {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    /// The size a function is baked at, where the storage requirement takes it from this input
    /// (`ResolutionSource::FromInput`); an image keeps its own.
    #[hir_node(no_setter)]
    pub resolution: Option<InputPin<DtyImageSize>>,
    /// How far from the points it is evaluated at what reads it calls a function wired into
    /// `image`, in the scene's units, where the storage requirement takes it from this input
    /// (`Dilation::FromInput`).
    #[hir_node(no_setter)]
    pub dilation: Option<InputPin<DtyNumber>>,
    image_type: DataType,
}

impl HirAsImage {
    /// An image of `image_type`, converted to what `accepts` - what its reader accepts - and
    /// stored as `storage` says. An internal error where `storage` takes its resolution or its
    /// dilation from another input than its `resolution` or its `dilation`.
    pub fn new(
        image_type: DataType,
        accepts: AcceptedEncodings,
        storage: StorageRequirement,
    ) -> Result<Self> {
        let resolution = match &storage.resolution {
            ResolutionSource::FromInput(slot) => {
                verify_named(slot, RESOLUTION)?;
                Some(InputPin::new(RESOLUTION))
            }
            ResolutionSource::Native
            | ResolutionSource::RenderSize
            | ResolutionSource::HostFootprint => None,
        };
        let dilation = match &storage.dilation {
            Dilation::FromInput(slot) => {
                verify_named(slot, DILATION)?;
                Some(InputPin::new(DILATION))
            }
            Dilation::AtItsPoints | Dilation::Unbounded => None,
        };
        let image = InputPin::new_typed("image", image_type.clone())
            .with_accepts(accepts)
            .with_storage(storage);
        Ok(Self {
            label: None,
            image,
            resolution,
            dilation,
            image_type,
        })
    }

    /// An image output's: a function baked at the render size into a texture any shader samples.
    pub fn at_render_size(image_type: DataType) -> Result<Self> {
        let storage = StorageRequirement::new(
            StorageFormats::Sampled(SampleType::Float { filterable: true }),
            ResolutionSource::RenderSize,
        );
        Self::new(image_type, AcceptedEncodings::Any, storage)
    }

    /// What it is given, as it is; known whatever it is given where its reader stores one
    /// encoding in one format: a function baked into it, an image converted to it.
    fn produces(&self) -> ProducedEncoding {
        let root = (self.image.accepts.iter()).find(|(path, ..)| path.is_root());
        if let Some((_, AcceptedEncodings::List(encodings), Some(storage))) = root
            && let ([encoding], StorageFormats::One(format)) =
                (encodings.as_slice(), &storage.formats)
            && let Ok(stored) = Stored::new(*encoding, *format)
        {
            return ProducedEncoding::Fixed(Held::Stored(stored));
        }
        same_as_pin(&self.image.name)
    }
}

/// An internal error where the storage requirement names `slot` the input giving its `name`,
/// which only its input `name` gives.
fn verify_named(slot: &SlotId, name: &str) -> Result<()> {
    if *slot != SlotId::new(name)? {
        return Err(internal_error!(
            "an image taking its `{name}` from `{slot}`, which only `{name}` gives"
        ));
    }
    Ok(())
}

impl DataOutputNode for HirAsImage {
    fn data_type(&self) -> DataType {
        self.image_type.clone()
    }
}

impl_ir_node!(boxed HirAsImage => typed, AsImage, produces Self::produces);
