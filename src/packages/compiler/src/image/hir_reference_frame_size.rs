use crate::gpu_helpers::REFERENCE_FRAME_HEIGHT_IN_PIXELS;
use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyInteger};
use slots::prelude::IntegerValue;
use slots::{InheritedRole, ResolvedConversion, Rounding, WireReading};
use utils::Result;

/// The size of the reference frame of the render's aspect: as wide as that aspect makes it,
/// [`REFERENCE_FRAME_HEIGHT_IN_PIXELS`] high - what a simulation evaluates its functions in,
/// whatever the output's resolution: one texel per footprint of its kernels, the size a function
/// is baked at for one (`ResolutionSource::HostFootprint`).
#[derive(Debug, Clone, HirNode)]
pub struct HirReferenceFrameSize {
    pub label: Option<String>,
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl HirReferenceFrameSize {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::IMAGE_SIZE)]
    }
}

impl TypedHirNode for HirReferenceFrameSize {
    type Outputs = Result<OutputPin<DtyImageSize>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let render_size = {
            let mut size = HirSplitImageSize::new();
            size.size.connect(self.render_size.require_producer()?);
            graph.add_node(size)
        };
        let width = {
            let mut width = HirMathExpression::new(format!(
                "{REFERENCE_FRAME_HEIGHT_IN_PIXELS} * {{width}} / {{height}}"
            ));
            width.input_pin("width")?.connect(render_size.width)?;
            width.input_pin("height")?.connect(render_size.height)?;
            let width = graph.add_node(width);
            let mut whole = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
            whole.conversion =
                ResolvedConversion::of_reading(WireReading::NumberToInteger(Rounding::Round));
            whole.input.connect(width)?;
            graph.add_node(whole)
        };
        let mut size = HirImageSizeFromComponents::new();
        size.label = Some(self.label.unwrap_or_else(|| "reference frame size".into()));
        size.width.connect(width);
        size.height
            .connect(graph.add_node(HirConstant::new(IntegerValue(
                REFERENCE_FRAME_HEIGHT_IN_PIXELS.into(),
            ))));
        Ok(graph.add_node(size))
    }
}
