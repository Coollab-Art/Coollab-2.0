//! The pass making every encoding a contract the compiler satisfies: where a
//! colour arrives at an input in an encoding the input does not accept, it
//! inserts a conversion to the input's best accepted one. It runs once per
//! unit, after expansion and before codegen.

use crate::data_graph::DataNode;
use crate::ir::{DtnConstant, DtnConvertImageEncoding, IrGraph, IrNode};
use slots::prelude::ImageEncodingValue;
use crate::pin::{IntoOutputPin, NodeIndex, OutputPinAddress};
use slots::{Encoding, EncodingConversion, Produces, Shape, TypeKind};
use utils::{OptionExt, Result, unsupported_error};

/// Inserts the conversions `graph` needs: one before each input receiving a
/// colour - a value or an image - in an encoding it does not accept.
pub(crate) fn insert_conversions(graph: &mut IrGraph) -> Result<()> {
    // Never the conversions added here: they accept anything.
    let original_count = graph.nodes.len();
    for consumer in 0..original_count {
        let mut rewires = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("a node index out of the graph")?;
            for (pin_index, pin) in node.input_pins().iter().enumerate() {
                let (Some(accepts), Some(from)) = (pin.accepts(), pin.from()) else {
                    continue;
                };
                let Some(slot_type) = pin.data_type().as_slot().cloned() else {
                    continue;
                };
                let Some(simple) = slot_type.as_simple() else {
                    continue;
                };
                let kind = simple.kind();
                if !matches!(kind, TypeKind::SdrColor | TypeKind::Color) {
                    continue;
                }
                let incoming = produced_encoding(graph, from)?;
                let target = match accepts.conversion(kind, incoming.as_ref()) {
                    EncodingConversion::None => continue,
                    EncodingConversion::To(target) => target,
                    EncodingConversion::Checked => match accepts.listed(kind).and_then(|listed| listed.first().copied()) {
                        Some(best) => best,
                        None => {
                            return Err(unsupported_error!(
                                "an input whose encoding is another input's"
                            ));
                        }
                    },
                };
                if simple.shape() != Shape::Image {
                    // A value carries no encoding at runtime: one known only
                    // then was converted by whoever passed it.
                    if incoming.is_none() {
                        continue;
                    }
                    if same_colour(incoming.as_ref(), &target) {
                        continue;
                    }
                    return Err(unsupported_error!(
                        "converting a colour value from {incoming:?} to {target:?}"
                    ));
                }
                rewires.push((pin_index, from, target));
            }
        }
        for (pin_index, from, target) in rewires {
            let target = graph.add_atomic(DtnConstant::new(ImageEncodingValue(target)));
            let mut conversion = DtnConvertImageEncoding::new();
            conversion.image.from = Some(from);
            conversion.target.connect(target);
            let converted = graph.add_atomic(conversion);
            let node = graph
                .nodes
                .get_mut(consumer)
                .internal_context("a node index out of the graph")?;
            let mut pins = node.input_pins_mut();
            let pin = pins
                .get_mut(pin_index)
                .internal_context("an input pin out of its node")?;
            pin.connect_dyn(converted.into_output_pin())?;
        }
    }
    Ok(())
}

/// The encoding what `from` produces is in, when the compiler knows it;
/// `None` when only the data says, at runtime.
fn produced_encoding(graph: &IrGraph, from: OutputPinAddress) -> Result<Option<Encoding>> {
    let NodeIndex(index) = from.node;
    let node = graph
        .nodes
        .get(index)
        .internal_context("a pin wired to a node out of the graph")?;
    Ok(match node {
        IrNode::UninitializedImage(image) => Some(image.encoding),
        IrNode::FlatColorImage(_) => Some(Encoding::SRGB_U8_STRAIGHT),
        IrNode::Call(_) => {
            let spec = node
                .output_pin_specs()
                .into_iter()
                .nth(from.output)
                .internal_context("a call's output out of its outputs")?;
            match spec.produces {
                Some(Produces::Fixed(encoding)) => Some(encoding),
                Some(_) | None => None,
            }
        }
        // What every other node makes is known from its data alone: a file
        // decoded, a pass rendering into what its attachment holds.
        _ => None,
    })
}

/// Whether two colour encodings hold one colour the same way: a value's
/// width is the one place it narrows, a uniform's write.
fn same_colour(a: Option<&Encoding>, b: &Encoding) -> bool {
    a.and_then(Encoding::alpha) == b.alpha()
        && a.and_then(colour_space) == colour_space(b)
}

fn colour_space(encoding: &Encoding) -> Option<slots::ColorSpace> {
    match encoding {
        Encoding::SdrColor { space, .. } | Encoding::Color { space, .. } => Some(*space),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::DtnUninitializedImage;
    use crate::test_utils::codegen_blocking;
    use crate::pin::InputPin;
    use runtime::operations::prelude::{DtyImage, Operation};
    use slots::{Accepts, AlphaEncoding, ColorAccepts, ColorSpace, NormalizedWidth, Part};

    fn linear_premultiplied() -> Accepts {
        Accepts::Color(ColorAccepts {
            spaces: Part::List(vec![ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
            widths: Part::List(vec![NormalizedWidth::F16]),
        })
    }

    /// An image whose encoding its reader accepts goes straight in; another
    /// gets a conversion, and the graph still codegens.
    #[test]
    fn a_conversion_is_inserted_only_on_a_mismatch() {
        for (accepts, converts) in [
            (Accepts::only(Encoding::SRGB_U8_STRAIGHT), false),
            (linear_premultiplied(), true),
        ] {
            let mut graph = IrGraph::new();
            let mut image = DtnUninitializedImage::new(Encoding::SRGB_U8_STRAIGHT).unwrap();
            image.size.connect(graph.test_render_size_parameter());
            let image = graph.add_node(image);
            let mut reader = crate::ir::DtnResizeImage::new();
            reader.image = InputPin::<DtyImage>::new("image").with_accepts(accepts);
            reader.image.connect(image);
            reader
                .placement
                .connect(graph.add_node(crate::ir::DtnConstant::new(
                    runtime::operations::prelude::ResizePlacement::Fit,
                )));
            reader.filter.connect(graph.add_node(crate::ir::DtnConstant::new(
                runtime::operations::prelude::InterpolationFilter::Linear,
            )));
            reader.target_size.connect(graph.test_render_size_parameter());
            let resized = graph.add_node(reader);
            graph.set_output(resized);
            insert_conversions(&mut graph).unwrap();
            let function = codegen_blocking(&graph).unwrap();
            let has_conversion = function
                .entry_function()
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::ConvertImageEncoding(_)));
            assert_eq!(has_conversion, converts);
        }
    }
}
