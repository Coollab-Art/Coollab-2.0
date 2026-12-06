use crate::gpu_helpers::HirInitialColorAttachment;
use crate::hir_graph::HirGraph;
use crate::image::image_type_of;
use crate::ir::{HirJoinImageEncodings, HirRenderPipeline, StoredSlot};
use crate::pin::{OutputPin, TypedAtConstruction};
use runtime::operations::prelude::DtyImageEncoding;
use runtime::operations::wgpu;
use runtime::texture_format_of;
use slots::{LeafType, Stored};
use utils::{Result, internal_error};

/// What a pass renders into: how its image stores what it holds, known when
/// compiling - its maker states the encoding and the format together, since
/// a format alone never tells what its numbers mean - or what a pin gives at
/// runtime: a filter rendering in the join of its images' ([`Self::join_of`]),
/// so a 16-bit or an overshooting image keeps its precision or its overshoot.
#[derive(Debug, Clone)]
pub enum ColorTarget {
    Fixed(Stored),
    /// An image of `image_type`, stored as `encoding` gives.
    FromPin {
        image_type: LeafType,
        encoding: OutputPin<DtyImageEncoding>,
    },
}

impl From<Stored> for ColorTarget {
    fn from(stored: Stored) -> Self {
        Self::Fixed(stored)
    }
}

impl ColorTarget {
    /// A `Color` image in the join of the encodings of `images`
    /// (`slots::Stored::join`), computed at runtime by a
    /// `HirJoinImageEncodings` added to `graph`. Errs on no image, which
    /// joins nothing.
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
        Ok(Self::FromPin {
            image_type: LeafType::COLOR_IMAGE,
            encoding: graph.add_node(join),
        })
    }

    /// [`Self::join_of`] `images`, or `stored` for no image: a foreign
    /// shader's target, a generator's reading none
    /// (`shader_utils::foreign_output_produces`).
    pub fn join_of_or(
        graph: &mut HirGraph,
        images: &[OutputPin<TypedAtConstruction>],
        stored: Stored,
    ) -> Result<Self> {
        if images.is_empty() {
            Ok(Self::Fixed(stored))
        } else {
            Self::join_of(graph, images)
        }
    }

    /// The type of the image a pass renders into it.
    pub fn image_type(&self) -> LeafType {
        match self {
            Self::Fixed(stored) => image_type_of(&stored.encoding()),
            Self::FromPin { image_type, .. } => image_type.clone(),
        }
    }

    /// The pins of a HirNode taking it, the one giving it at runtime named
    /// `pin_name`. Errs on data no texture stores.
    pub(crate) fn slot(&self, pin_name: &str) -> Result<StoredSlot> {
        match self {
            Self::Fixed(stored) => StoredSlot::fixed(*stored),
            Self::FromPin {
                image_type,
                encoding,
            } => StoredSlot::from_pin(pin_name, image_type.clone(), *encoding),
        }
    }

    /// Adds the colour target rendering into it to `pipeline`, at its next
    /// `@location`, writing every channel. Linking errs on a `blend` into a
    /// format that can't blend (32-bit floats), which a join may give.
    pub fn add_to(
        &self,
        pipeline: &mut HirRenderPipeline,
        blend: Option<wgpu::BlendState>,
    ) -> Result<()> {
        match self {
            Self::Fixed(stored) => pipeline.add_color_target(wgpu::ColorTargetState {
                format: texture_format_of(stored.value_type(), &stored.format())?,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            }),
            Self::FromPin { encoding, .. } => pipeline.add_color_target_from_pin(*encoding, blend),
        }
        Ok(())
    }

    /// The attachment a pass renders into it through, its size and clear
    /// colour unplugged.
    pub fn initial_color_attachment(&self) -> Result<HirInitialColorAttachment> {
        match self {
            Self::Fixed(stored) => HirInitialColorAttachment::new(*stored),
            Self::FromPin {
                image_type,
                encoding,
            } => HirInitialColorAttachment::encoded_from_pin(image_type.clone(), *encoding),
        }
    }
}
