use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedEncodings, Dilation, Held, ProducedEncoding, ResolutionSource, SampleType, SlotId,
    StorageFormats, StorageRequirement, Stored,
};
use utils::{Result, internal_error};

/// The name of the pin a [`HirStored`] taking its resolution from an input reads it from.
const RESOLUTION: &str = "resolution";
/// The name of the pin a [`HirStored`] taking its dilation from an input reads it from.
const DILATION: &str = "dilation";

/// What is wired into `image`, its values stored data: an image passed on as it is, a
/// ValueFunction baked into one as the pin's storage requirement says (`insert_bakes`). Where data
/// is read through no input of a HirNode of its own - a graph's image output, the root's, a
/// function a composition reads through a bake (`worth_baking`), an input of a composite whose
/// bake takes its resolution or its dilation from another of its inputs, gone once it expands
/// (Image Pixels' resolution) - it says that the function is stored there, and how. Lowers to
/// nothing.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirStored {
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
    /// What it holds whatever it is given, where it is made to store it ([`Self::stored_as`]).
    stored: Option<Stored>,
}

impl HirStored {
    /// The input a function baked at a resolution from an input takes it from.
    pub(crate) const RESOLUTION: &str = RESOLUTION;
    /// The input a function baked over a region its readers grow from another input takes it from.
    pub(crate) const DILATION: &str = DILATION;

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
            stored: None,
        })
    }

    /// A colour image holding `stored`: a function baked into it, an image converted to it, at
    /// `resolution`, as `new` takes it.
    pub fn stored_as(stored: Stored, resolution: ResolutionSource) -> Result<Self> {
        let storage = StorageRequirement::new(StorageFormats::One(stored.format()), resolution);
        let accepts = AcceptedEncodings::only(stored.encoding());
        Ok(Self {
            stored: Some(stored),
            ..Self::new(DataType::COLOR_IMAGE, accepts, storage)?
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

    /// What it is given, as it is; what it stores where it is made to store one thing.
    fn produces(&self) -> ProducedEncoding {
        match self.stored {
            Some(stored) => ProducedEncoding::Fixed(Held::Stored(stored)),
            None => same_as_pin(&self.image.name),
        }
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

impl DataOutputNode for HirStored {
    fn data_type(&self) -> DataType {
        self.image_type.clone()
    }
}

impl_ir_node!(boxed HirStored => typed, Stored, produces Self::produces);
