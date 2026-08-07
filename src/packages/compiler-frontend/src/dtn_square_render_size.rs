use compiler_backend::ir::*;
use runtime::operations::prelude::{DataType, DtyImageSize};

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
        let mut render_size: InputPin<DtyImageSize> = InputPin::new("render_size"); // TODO should not create pins manually. Probably this whole DtnRenderSizeExpression needs a review
        render_size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(DtnRenderSizeExpression {
            label: Some(
                self.label
                    .unwrap_or_else(|| "Square (height x height)".into()),
            ),
            render_size: IrRenderSize {
                width: Some("$HEIGHT".to_string()),
                height: Some("$HEIGHT".to_string()),
                render_size: Some(render_size),
                named_inputs: vec![],
            },
        })
    }
}
