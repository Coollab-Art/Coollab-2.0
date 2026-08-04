use compiler_backend::ir::{
    DtnRenderSize, DtnRenderSizeExpression, InputPin, IrGraph, IrRenderSize, OutputPin,
};
use runtime::operations::prelude::DtyImageSize;

/// A render size of height x height - a debug/test helper: sub-renders stay
/// undistorted and `n` of them pack exactly into a `side_by_side` frame of
/// width `n * height`.
pub fn square_render_size(graph: &mut IrGraph) -> OutputPin<DtyImageSize> {
    let mut render_size_pin: InputPin<DtyImageSize> = InputPin::new("render_size"); // TODO should not create pins manually. Probably this whole DtnRenderSizeExpression needs a review
    render_size_pin.connect(graph.add_node(DtnRenderSize));
    graph.add_node(DtnRenderSizeExpression {
        label: Some("Square (height x height)".into()),
        render_size: IrRenderSize {
            width: Some("$HEIGHT".to_string()),
            height: Some("$HEIGHT".to_string()),
            render_size: Some(render_size_pin),
            named_inputs: vec![],
        },
    })
}
