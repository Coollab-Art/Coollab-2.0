use crate::hir_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyImageSize, DtyInteger, DtyNumber};
use slots::{ResolvedConversion, Rounding, WireReading};
use utils::Result;

/// `size` times `scale`, each side rounded, at least one pixel: the render size a placement at a
/// resolution scale gives what it places (`UiNode::resolution_scale`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirScaledImageSize {
    pub label: Option<String>,
    pub size: InputPin<DtyImageSize>,
    /// Greater than 0: past 1 it supersamples.
    scale: f64,
}

impl HirScaledImageSize {
    pub fn new(scale: f64) -> Self {
        hir_scaled_image_size_with_pins!({
            label: None,
            scale,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::IMAGE_SIZE)]
    }
}

impl TypedHirNode for HirScaledImageSize {
    type Outputs = Result<OutputPin<DtyImageSize>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let split = {
            let mut split = HirSplitImageSize::new();
            split.size.connect(self.size.require_producer()?);
            graph.add_node(split)
        };
        let scale = self.scale;
        let mut scaled = |side: OutputPin<DtyInteger>| -> Result<OutputPin<DtyInteger>> {
            let mut times = HirMathExpression::new(format!("max({{side}} * {scale:?}, 1.0)"));
            times.input_pin("side")?.connect(side)?;
            let times: OutputPin<DtyNumber> = graph.add_node(times);
            let mut whole = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
            whole.conversion =
                ResolvedConversion::of_reading(WireReading::NumberToInteger(Rounding::Round));
            whole.input.connect(times)?;
            Ok(graph.add_node(whole))
        };
        let mut size = HirImageSizeFromComponents::new();
        size.label = Some(self.label.unwrap_or_else(|| "scaled render size".into()));
        size.width.connect(scaled(split.width)?);
        size.height.connect(scaled(split.height)?);
        Ok(graph.add_node(size))
    }
}
