use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedEncodings, ProducedEncoding, ResolutionSource, SampleType, SlotId, StorageFormats,
    StorageRequirement,
};
use utils::{Result, internal_error};

/// The name of the pin a [`HirAsImage`] taking its resolution from an input reads it from.
const RESOLUTION: &str = "resolution";

/// What is wired into `image`, as an image: an image passed on as it is, a ValueFunction baked
/// into one as the pin's storage requirement says (`insert_bakes`). Where data is read through no
/// input of a HirNode of its own - a graph's image output, the root's, a particle rule's function
/// needing the fragment stage, an input of a composite whose bake takes its resolution from
/// another of its inputs, gone once it expands (Image Pixels' resolution) - it says that the
/// function is stored there, and how. Lowers to nothing.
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
    /// `image`, each in the scene's units: a bake of it covers the frame grown by each
    /// (`HirBakeRegion`), the frame alone where there is none.
    pub growths: Vec<InputPin<DtyNumber>>,
    /// Each reader calling a function wired into `image` anywhere, as a warning names it: a bake
    /// of it covers the frame only.
    pub reads_anywhere: Vec<String>,
    image_type: DataType,
}

impl HirAsImage {
    /// An image of `image_type`, converted to what `accepts` - what its reader accepts - and
    /// stored as `storage` says. An internal error where `storage` takes its resolution from
    /// another input than its `resolution`.
    pub fn new(
        image_type: DataType,
        accepts: AcceptedEncodings,
        storage: StorageRequirement,
    ) -> Result<Self> {
        let resolution = match &storage.resolution {
            ResolutionSource::FromInput(slot) if *slot == SlotId::new(RESOLUTION)? => {
                Some(InputPin::new(RESOLUTION))
            }
            ResolutionSource::FromInput(slot) => {
                return Err(internal_error!(
                    "an image taking its resolution from `{slot}`, which only `{RESOLUTION}` gives"
                ));
            }
            ResolutionSource::Native
            | ResolutionSource::RenderSize
            | ResolutionSource::HostFootprint => None,
        };
        let image = InputPin::new_typed("image", image_type.clone())
            .with_accepts(accepts)
            .with_storage(storage);
        Ok(Self {
            label: None,
            image,
            resolution,
            growths: Vec::new(),
            reads_anywhere: Vec::new(),
            image_type,
        })
    }

    /// What reads it calls a function wired into `image` as far as `growth` from its points too.
    pub fn add_growth(&mut self, growth: OutputPin<DtyNumber>) {
        let mut pin = InputPin::new(format!("growth_{}", self.growths.len()));
        pin.connect(growth);
        self.growths.push(pin);
    }

    /// An image output's: a function baked at the render size into a texture any shader samples.
    pub fn at_render_size(image_type: DataType) -> Result<Self> {
        let storage = StorageRequirement {
            formats: StorageFormats::Sampled(SampleType::Float { filterable: true }),
            resolution: ResolutionSource::RenderSize,
        };
        Self::new(image_type, AcceptedEncodings::Any, storage)
    }

    /// What it is given, as it is.
    fn produces(&self) -> ProducedEncoding {
        same_as_pin(&self.image.name)
    }
}

impl DataOutputNode for HirAsImage {
    fn data_type(&self) -> DataType {
        self.image_type.clone()
    }
}

impl_ir_node!(boxed HirAsImage => typed, AsImage, produces Self::produces);
