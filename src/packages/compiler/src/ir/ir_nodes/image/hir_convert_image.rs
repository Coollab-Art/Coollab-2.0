use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction, named_by_pin};
use runtime::operations::prelude::*;
use slots::AcceptedEncodings;
use slots::{
    ColorLosses, LeafType, ProducedEncoding, ResolvedConversion,
    ResolvedValueConversion, SlotType, Stored, ValueTypeStep, WireReading,
};

/// `image` in the `target` encoding, passed through when it already is: what
/// the compiler inserts before a reader that accepts another
/// (`insert_conversions`). Fitted to a size too (`fitted`), it decodes,
/// filters in linear premultiplied light and encodes in one blit.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirConvertImage {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings and formats
    /// its reader accepts. Only for a conversion that keeps the size.
    pub also_accepted: Vec<Stored>,
    /// How an image loses what `target` can't hold - its alpha, its
    /// `Radiance` shown as a `Color` - as its reader declares
    /// (`Accepts::alpha_removal`, `Accepts::radiance_to_color`), or as a
    /// wire chose.
    pub losses: ColorLosses,
    /// A wire's ValueType conversion and fit, per pixel (a remap, a
    /// luminance): only where the user graph asks one, read with the image's
    /// own encoding at runtime. Never `Radiance` shown as a `Color`, which
    /// is one of its `losses`.
    pub value_conversion: ResolvedValueConversion,
    /// What its image is: what it received, or, through a wire's
    /// conversion, what the input it feeds reads. Only the encoding is
    /// converted at runtime; the type is the IR's.
    pub output_type: LeafType,
    /// The reader to warn of when it clamps a `Color` past 1 that only the
    /// image's data says it holds (`OpConvertImage::runtime_clamp_warning`).
    pub runtime_clamp_warning: Option<ClampedReading>,
    #[hir_node(pin_in = "target_size")]
    pub(crate) fitted: Option<Fitting>,
}

/// The size a converted image is fitted to, and how
/// (`HirConvertImage::fitted`).
#[derive(Debug, Clone)]
pub(crate) struct Fitting {
    pub(crate) target_size: InputPin<DtyImageSize>,
    pub(crate) behaviour: ResizeBehaviour,
}

impl HirConvertImage {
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

    /// Converts as a wire does: `conversion` applied per pixel, which makes
    /// it an image of `output_type` (`convert_image_with`).
    pub(crate) fn with_conversion(conversion: ResolvedConversion, output_type: LeafType) -> Self {
        let radiance = conversion.radiance_to_color();
        let value_conversion = match conversion.value.value_type_step {
            Some(ValueTypeStep::Reading(WireReading::RadianceToColor(_))) => {
                ResolvedValueConversion {
                    value_type_step: None,
                    ..conversion.value
                }
            }
            _ => conversion.value,
        };
        Self {
            losses: ColorLosses {
                alpha: conversion.alpha.unwrap_or_default(),
                radiance,
            },
            value_conversion,
            output_type,
            ..Self::default()
        }
    }
}

impl Default for HirConvertImage {
    fn default() -> Self {
        hir_convert_image_with_pins!({
            label: None,
            also_accepted: Vec::new(),
            losses: ColorLosses::default(),
            value_conversion: ResolvedValueConversion::default(),
            output_type: LeafType::RADIANCE_IMAGE,
            runtime_clamp_warning: None,
            fitted: None,
        })
    }
}

impl HirConvertImage {
    /// Its target, unless what arrives may pass through as another.
    fn produces(&self) -> ProducedEncoding {
        if self.also_accepted.is_empty() {
            named_by_pin(&self.target.name)
        } else {
            ProducedEncoding::AtRuntime
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.data_type())
                .producing(self.produces(), None),
        ]
    }
}

impl IntoIrNode for HirConvertImage {
    fn into_node(self) -> IrNode {
        IrNode::ConvertImage(Box::new(self))
    }
}

/// Erased: the image's type is `output_type`.
impl DataOutputNode for HirConvertImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.output_type.clone()))
    }
}

impl TypedHirNode for HirConvertImage {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
