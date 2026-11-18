use crate::data_graph::{DataGraph, ErasedDataNode};
use crate::ir::{DtnConstant, DtnResizeImage};
use runtime::operations::prelude::{DtyImage, InterpolationFilter, ResizePlacement};
use utils::Result;

/// `root`, the unit a driver renders, as it is shown: an image output fitted
/// to the render size its driver gives - letterboxed, filtered linearly - so
/// every sink gets exactly the size it asked for, and the fit is an op of the
/// graph, cached and profiled like any. A value output stays as it is. Only
/// the root is sized: a scene placed in it keeps its own size until it
/// reaches the root (`253-Root Fitted to the Render Size.md`).
pub fn fitted_to_render_size(root: Box<dyn ErasedDataNode>) -> Result<Box<dyn ErasedDataNode>> {
    let outputs_an_image = matches!(
        root.output_pin_specs().as_slice(),
        [output] if output.data_type.is_image()
    );
    if !outputs_an_image {
        return Ok(root);
    }
    let mut graph = DataGraph::new();
    let image = graph.add_erased_node(root).output_pin()?.try_typed::<DtyImage>()?;
    let mut fit = DtnResizeImage::new();
    fit.image.connect(image);
    fit.target_size.connect(graph.render_size());
    fit.placement
        .connect(graph.add_node(DtnConstant::new(ResizePlacement::Fit)));
    fit.filter
        .connect(graph.add_node(DtnConstant::new(InterpolationFilter::Linear)));
    let fitted = graph.add_node(fit);
    graph.set_output(fitted);
    Ok(Box::new(graph))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_graph::DataGraph;
    use crate::image::flat_color_image;
    use crate::ir::DtnConstant;
    use crate::test_utils::compile_blocking;
    use slots::prelude::{ColorValue, ImageSizeValue, NumberValue};
    use slots::{InheritedRole, Role};
    use utils::ImageSize;

    /// A 4x4 red image, whatever the render size.
    fn fixed_size_image() -> DataGraph {
        let mut graph = DataGraph::new();
        let size = graph.add_node(DtnConstant::new(ImageSizeValue(
            ImageSize::new(4, 4).unwrap(),
        )));
        let image = flat_color_image(&mut graph, size, ColorValue::new(1., 0., 0., 1.));
        graph.set_output(image);
        graph
    }

    fn reads_the_render_size(root: Box<dyn ErasedDataNode>) -> bool {
        compile_blocking(root)
            .unwrap()
            .entry_function()
            .parameters
            .values()
            .any(|parameter| {
                parameter.role == Some(Role::Inherited(InheritedRole::render_size()))
            })
    }

    /// An image root of its own size reads the render size its driver gives,
    /// to fit to it.
    #[test]
    fn an_image_root_is_fitted_to_the_render_size() {
        assert!(!reads_the_render_size(Box::new(fixed_size_image())));
        let fitted = fitted_to_render_size(Box::new(fixed_size_image())).unwrap();
        assert!(reads_the_render_size(fitted));
    }

    /// A value has no size: it is left as it is, and reads no render size.
    #[test]
    fn a_value_root_is_not_fitted() {
        let mut graph = DataGraph::new();
        let number = graph.add_node(DtnConstant::new(NumberValue(1.0)));
        graph.set_output(number);
        let root = fitted_to_render_size(Box::new(graph)).unwrap();
        assert!(!reads_the_render_size(root));
    }
}
