use crate::hir_graph::HirGraph;
use crate::image::image_type_of;
use crate::ir::codegen::Codegen;
use crate::ir::{FixedOrFromPinSlot, HirJoinImageEncodings, HirRenderPipeline};
use crate::pin::{InputPin, InputPinGroup, InputPinView, OutputPin, TypedAtConstruction, named_by_pin};
use runtime::operations::prelude::{DtyImageEncoding, EncodingSource};
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::{LeafType, ProducedEncoding, Stored};
use utils::{Result, internal_error};

/// The name of the pin giving a target stored as it is known only at runtime, in the HirNode
/// taking it.
const STORED_PIN_NAME: &str = "color_target_stored";

/// What a pass renders into, or an image is made for one to: how its image stores what it
/// holds, known when compiling - its maker states the encoding and the format together, since a
/// format alone never tells what its numbers mean - or what a pin gives at runtime: a filter
/// rendering in the join of its images' ([`Self::join_of`]), so a 16-bit or an overshooting
/// image keeps its precision or its overshoot. The pins of the HirNode taking it.
#[derive(Debug, Clone)]
pub struct ColorTarget {
    stored: FixedOrFromPinSlot<Stored>,
    image_type: LeafType,
}

impl From<Stored> for ColorTarget {
    /// Codegen errs for data no texture stores.
    fn from(stored: Stored) -> Self {
        Self {
            stored: FixedOrFromPinSlot::Fixed { value: stored },
            image_type: image_type_of(&stored.encoding()),
        }
    }
}

impl ColorTarget {
    /// An image of `image_type`, stored as `stored` gives at runtime. Errs for a type of no
    /// image.
    pub fn from_pin(image_type: LeafType, stored: OutputPin<DtyImageEncoding>) -> Result<Self> {
        if !image_type.is_image() {
            return Err(internal_error!(
                "an image stored as known at runtime typed {image_type:?}, which is no image"
            ));
        }
        let mut pin = InputPin::new(STORED_PIN_NAME);
        pin.connect(stored);
        Ok(Self {
            stored: FixedOrFromPinSlot::FromPin { encoding: pin },
            image_type,
        })
    }

    /// A `Color` image in the join of how `images` are stored (`slots::Stored::join`),
    /// computed at runtime by a `HirJoinImageEncodings` added to `graph`. Errs on no image,
    /// which joins nothing.
    pub fn join_of(
        graph: &mut HirGraph,
        images: &[OutputPin<TypedAtConstruction>],
    ) -> Result<Self> {
        if images.is_empty() {
            return Err(internal_error!("a pass renders in the join of no image"));
        }
        let mut join = HirJoinImageEncodings::new();
        for image in images {
            join.add_image(image.clone())?;
        }
        Self::from_pin(LeafType::COLOR_IMAGE, graph.add_node(join))
    }

    /// [`Self::join_of`] `images`, or `stored` for no image: a foreign shader's target, a
    /// generator's reading none (`shader_utils::foreign_output_produces`).
    pub fn join_of_or(
        graph: &mut HirGraph,
        images: &[OutputPin<TypedAtConstruction>],
        stored: Stored,
    ) -> Result<Self> {
        if images.is_empty() {
            Ok(stored.into())
        } else {
            Self::join_of(graph, images)
        }
    }

    /// The type of the image a pass renders into it.
    pub fn image_type(&self) -> &LeafType {
        &self.image_type
    }

    /// What an image stored this way produces.
    pub(crate) fn produces(&self) -> ProducedEncoding {
        match &self.stored {
            FixedOrFromPinSlot::Fixed { value } => ProducedEncoding::stored(*value),
            FixedOrFromPinSlot::FromPin { encoding } => named_by_pin(&encoding.name),
        }
    }

    /// Adds the colour target rendering into it to `pipeline`, at its next `@location`,
    /// writing every channel. Errs on data no texture stores; linking errs on a `blend` into
    /// a format that can't blend (32-bit floats), which a join may give.
    pub fn add_to(
        &self,
        pipeline: &mut HirRenderPipeline,
        blend: Option<wgpu::BlendState>,
    ) -> Result<()> {
        match &self.stored {
            FixedOrFromPinSlot::Fixed { value } => {
                pipeline.add_color_target(wgpu::ColorTargetState {
                    format: texture_format_of(value)?,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                });
            }
            FixedOrFromPinSlot::FromPin { encoding } => {
                pipeline.add_color_target_from_pin(encoding.require_producer()?, blend);
            }
        }
        Ok(())
    }

    /// Errs on data no texture stores.
    pub(crate) fn lower(&self, codegen: &mut Codegen<'_>) -> Result<EncodingSource> {
        if let FixedOrFromPinSlot::Fixed { value } = &self.stored {
            texture_format_of(value)?;
        }
        self.stored.lower(codegen)
    }
}

impl InputPinGroup for ColorTarget {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.stored.input_pins()
    }

    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.stored.input_pins_mut()
    }
}
