use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyImageSize, ImageSizeComponent};

/// A render size of height x height
#[derive(Debug, Clone, Default, DataNode)]
pub struct DtnSquareRenderSize {
    pub label: Option<String>,
}

impl DtnSquareRenderSize {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::ImageSize)]
    }
}

impl TypedDataNode for DtnSquareRenderSize {
    type Outputs = OutputPin<DtyImageSize>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let render_size = graph.add_node(DtnRenderSize);
        let height = {
            let mut height = DtnImageSizeComponent::new(ImageSizeComponent::Height);
            height.size.connect(render_size);
            graph.add_node(height)
        };
        let mut size = DtnImageSizeFromComponents::new();
        size.label = Some(
            self.label
                .unwrap_or_else(|| "Square (height x height)".into()),
        );
        size.width.connect(height);
        size.height.connect(height);
        graph.add_node(size)
    }
}
