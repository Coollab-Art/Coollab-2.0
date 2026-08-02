use compiler_backend::ir::{
    InputPin, IrRenderSize, IrnGraph, IrnRenderSize, IrnRenderSizeExpression, NodeRef,
};
use runtime::operations::prelude::DtyImageSize;

/// A render size of height x height - a debug/test helper: sub-renders stay
/// undistorted and `n` of them pack exactly into a `side_by_side` frame of
/// width `n * height`.
pub fn square_render_size(graph: &mut IrnGraph) -> NodeRef<DtyImageSize> {
    let mut render_size_pin: InputPin<DtyImageSize> = InputPin::new("render_size"); // TODO should not create pins manually. Probably this whole IrnRenderSizeExpression needs a review
    render_size_pin.connect(graph.add_node(IrnRenderSize));
    graph.add_node(IrnRenderSizeExpression {
        label: Some("Square (height x height)".into()),
        render_size: IrRenderSize {
            width: Some("$HEIGHT".to_string()),
            height: Some("$HEIGHT".to_string()),
            render_size: Some(render_size_pin), // TODO why is the linter so confused ?
            named_inputs: vec![],
        },
    })
}
