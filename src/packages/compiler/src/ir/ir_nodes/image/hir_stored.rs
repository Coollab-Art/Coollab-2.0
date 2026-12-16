use crate::hir_graph::{DataOutputNode, HirGraph, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin, PinType, TypedAtConstruction, baked_data_type, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedEncodings, Dilation, Held, ProducedEncoding, ResolutionSource, SampleType, SlotId,
    StorageFormats, StorageRequirement, Stored,
};
use utils::{OptionExt, Result, internal_error};

/// What is wired into `image`, its values stored data: an ImageData passed on as it is, a
/// ValueFunction baked into one as the pin's storage requirement says (`insert_bakes`). Where data
/// is read through no input of a HirNode of its own - a graph's ImageFunction output, the root's,
/// a function a composition reads through a bake (`worth_baking`), an input of a composite whose
/// bake takes its resolution or its dilation from another of its inputs, gone once it expands
/// (Image Pixels' resolution) - it says that the function is stored there, and how. Lowers to
/// nothing.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirStored {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    /// The size a function is baked at, where the storage requirement takes it from this input
    /// (`ResolutionSource::FromInput`); an ImageData keeps its own.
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
    /// The name of the input giving the resolution, under `ResolutionSource::FromInput`.
    pub const RESOLUTION: &str = "resolution";
    /// The name of the input giving the dilation, under `Dilation::FromInput`.
    pub const DILATION: &str = "dilation";

    /// What a function of `image_type` wired into it is baked into at `size`, as `formats` allow,
    /// converted to what `accepts`; an ImageData passes as it is.
    pub fn at_size(
        image_type: DataType,
        accepts: AcceptedEncodings,
        formats: StorageFormats,
        size: OutputPin<DtyImageSize>,
    ) -> Result<Self> {
        let resolution = ResolutionSource::FromInput(SlotId::new(Self::RESOLUTION)?);
        let mut stored = Self::new(
            image_type,
            accepts,
            StorageRequirement::new(formats, resolution),
        )?;
        stored.connect_resolution(size)?;
        Ok(stored)
    }

    /// An ImageData of `image_type`, converted to what `accepts` - what its reader accepts - and
    /// stored as `storage` says. An internal error where `storage` takes its resolution or its
    /// dilation from another input than its `resolution` or its `dilation`.
    pub fn new(
        image_type: DataType,
        accepts: AcceptedEncodings,
        storage: StorageRequirement,
    ) -> Result<Self> {
        let resolution = match &storage.resolution {
            ResolutionSource::FromInput(slot) => {
                verify_named(slot, Self::RESOLUTION)?;
                Some(InputPin::new(Self::RESOLUTION))
            }
            ResolutionSource::Native
            | ResolutionSource::RenderSize
            | ResolutionSource::HostFootprint => None,
        };
        let dilation = match &storage.dilation {
            Dilation::FromInput(slot) => {
                verify_named(slot, Self::DILATION)?;
                Some(InputPin::new(Self::DILATION))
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

    /// A colour ImageData holding `stored`: a function baked into it at `size`, an ImageData
    /// converted to it.
    pub fn stored_as(stored: Stored, size: OutputPin<DtyImageSize>) -> Result<Self> {
        let formats = StorageFormats::One(stored.format());
        let accepts = AcceptedEncodings::only(stored.encoding());
        Ok(Self {
            stored: Some(stored),
            ..Self::at_size(DataType::COLOR_IMAGE, accepts, formats, size)?
        })
    }

    /// Connects `size` into its `resolution`: an internal error where its storage requirement
    /// takes no resolution from an input.
    pub fn connect_resolution(&mut self, size: OutputPin<DtyImageSize>) -> Result<()> {
        (self.resolution.as_mut())
            .internal_context("a bake takes its resolution from no input")?
            .connect(size);
        Ok(())
    }

    /// A function baked at `size` into a texture any shader samples.
    pub fn sampled_at_size(image_type: DataType, size: OutputPin<DtyImageSize>) -> Result<Self> {
        let formats = StorageFormats::Sampled(SampleType::Float { filterable: true });
        Self::at_size(image_type, AcceptedEncodings::Any, formats, size)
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

/// `producer` as an ImageData, into `graph`: a ValueFunction baked into what a reader of `reader`
/// reads ([`baked_data_type`]), at `size`, else at the render size, as an image output bakes one;
/// data as it is.
pub fn baked_as_image_data(
    graph: &mut HirGraph,
    producer: OutputPin<TypedAtConstruction>,
    reader: &DataType,
    size: Option<OutputPin<DtyImageSize>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let PinType::ValueFunction(function) = producer.pin_type() else {
        return Ok(producer);
    };
    let image_type = baked_data_type(&function, reader)?;
    let mut baked = match size {
        Some(size) => HirStored::sampled_at_size(image_type, size)?,
        None => HirStored::at_render_size(image_type)?,
    };
    baked.image.connect(producer)?;
    Ok(graph.add_node(baked))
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
