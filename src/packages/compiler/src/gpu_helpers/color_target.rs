use crate::data_graph::DataGraph;
use crate::gpu_helpers::DtnInitialColorAttachment;
use crate::image::rendered_image_slot;
use crate::ir::{DtnJoinImageEncodings, DtnRenderPipeline};
use crate::pin::{OutputPin, TypedAtConstruction};
use runtime::encoding_of_format;
use runtime::operations::prelude::DtyImageEncoding;
use runtime::operations::wgpu;
use slots::SimpleType;
use utils::{Result, internal_error};

/// What a pass renders into: a format known when compiling, or the format of
/// the encoding a pin gives at runtime - a filter rendering in the join of
/// its images' encodings ([`Self::join_of`]), so a 16-bit or an overshooting
/// image keeps its precision or its overshoot.
#[derive(Debug, Clone)]
pub enum ColorTarget {
    Format(wgpu::TextureFormat),
    /// An image of `image_type`, in the encoding `encoding` gives.
    FromPin {
        image_type: SimpleType,
        encoding: OutputPin<DtyImageEncoding>,
    },
}

impl From<wgpu::TextureFormat> for ColorTarget {
    fn from(format: wgpu::TextureFormat) -> Self {
        Self::Format(format)
    }
}

impl ColorTarget {
    /// A `Color` image in the join of the encodings of `images`
    /// (`slots::Encoding::join`), computed at runtime by a
    /// `DtnJoinImageEncodings` added to `graph`. Errs on no image, which
    /// joins nothing.
    pub fn join_of(
        graph: &mut DataGraph,
        images: &[OutputPin<TypedAtConstruction>],
    ) -> Result<Self> {
        if images.is_empty() {
            return Err(internal_error!("a pass renders in the join of no image"));
        }
        let mut join = DtnJoinImageEncodings::new();
        for image in images {
            join.add_image(image.clone())?;
        }
        Ok(Self::FromPin {
            image_type: SimpleType::COLOR_IMAGE,
            encoding: graph.add_node(join),
        })
    }

    /// [`Self::join_of`] `images`, or `format` for no image: a foreign
    /// shader's target, a generator's reading none
    /// (`shader_utils::foreign_output_produces`).
    pub fn join_of_or(
        graph: &mut DataGraph,
        images: &[OutputPin<TypedAtConstruction>],
        format: wgpu::TextureFormat,
    ) -> Result<Self> {
        if images.is_empty() {
            Ok(Self::Format(format))
        } else {
            Self::join_of(graph, images)
        }
    }

    /// The type of the image a pass renders into it.
    pub fn image_type(&self) -> Result<SimpleType> {
        match self {
            Self::Format(format) => Ok(rendered_image_slot(*format)?.0),
            Self::FromPin { image_type, .. } => Ok(image_type.clone()),
        }
    }

    /// Adds the colour target rendering into it to `pipeline`, at its next
    /// `@location`, writing every channel. Linking errs on a `blend` into a
    /// format that can't blend (32-bit floats), which a join may give.
    pub fn add_to(&self, pipeline: &mut DtnRenderPipeline, blend: Option<wgpu::BlendState>) {
        match self {
            Self::Format(format) => pipeline.add_color_target(wgpu::ColorTargetState {
                format: *format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            }),
            Self::FromPin { encoding, .. } => pipeline.add_color_target_from_pin(*encoding, blend),
        }
    }

    /// The attachment a pass renders into it through, its size and clear
    /// colour unplugged.
    pub fn initial_color_attachment(&self) -> Result<DtnInitialColorAttachment> {
        match self {
            Self::Format(format) => DtnInitialColorAttachment::new(encoding_of_format(*format)?),
            Self::FromPin {
                image_type,
                encoding,
            } => DtnInitialColorAttachment::encoded_from_pin(image_type.clone(), *encoding),
        }
    }
}
