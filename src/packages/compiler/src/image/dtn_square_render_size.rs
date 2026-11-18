use crate::data_graph::*;
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::{InheritedRole, Role};
use utils::Result;

/// A render size of height x height
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSquareRenderSize {
    pub label: Option<String>,
    pub render_size: InputPin<DtyImageSize>,
}

impl Default for DtnSquareRenderSize {
    fn default() -> Self {
        let mut node = dtn_square_render_size_with_pins!({ label: None });
        node.render_size.role = Some(Role::Inherited(InheritedRole::render_size()));
        node
    }
}

impl DtnSquareRenderSize {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("size", DataType::IMAGE_SIZE)]
    }
}

impl TypedDataNode for DtnSquareRenderSize {
    type Outputs = Result<OutputPin<DtyImageSize>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let render_size = self.render_size.require_producer()?;
        let height = {
            let mut height = DtnSplitImageSize::new();
            height.size.connect(render_size);
            graph.add_node(height).height
        };
        let mut size = DtnImageSizeFromComponents::new();
        size.label = Some(
            self.label
                .unwrap_or_else(|| "Square (height x height)".into()),
        );
        size.width.connect(height);
        size.height.connect(height);
        Ok(graph.add_node(size))
    }
}
