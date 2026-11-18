//! The pass making every encoding a contract the compiler satisfies: where a
//! colour arrives at an input in an encoding the input does not accept, it
//! inserts a conversion to the input's best accepted one. It runs once per
//! unit, after expansion and before codegen. See `254-Encodings as Contracts.md`.

use crate::data_graph::DataNode;
use crate::ir::{DtnConstant, DtnConvertImageEncoding, IrGraph, IrNode};
use slots::prelude::ImageEncodingValue;
use crate::pin::{InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, TypedAtConstruction};
use slots::prelude::ColorValue;
use slots::{Encoding, EncodingConversion, Produces, Shape, TypeKind};
use utils::{OptionExt, Result, unsupported_error};

/// Inserts the conversions `graph` needs: one before each input receiving a
/// colour image in an encoding it does not accept.
pub(crate) fn insert_conversions(graph: &mut IrGraph) -> Result<()> {
    // Only the nodes present before the pass: the conversions it adds accept
    // whatever arrives.
    let original_count = graph.nodes.len();
    for consumer in 0..original_count {
        let mut rewires = Vec::new();
        {
            let node = graph
                .nodes
                .get(consumer)
                .internal_context("a node index out of the graph")?;
            for (pin_index, pin) in node.input_pins().iter().enumerate() {
                if let Some(rewire) = conversion_needed(graph, *pin)? {
                    rewires.push((pin_index, rewire));
                }
            }
        }
        for (pin_index, Rewire { from, target, also_accepted }) in rewires {
            let target_pin = graph.add_atomic(DtnConstant::new(ImageEncodingValue(target)));
            let mut conversion = DtnConvertImageEncoding::new();
            conversion.image.connect_dyn(from)?;
            conversion.target.connect(target_pin);
            conversion.also_accepted = also_accepted;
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

/// A conversion to insert before an input.
struct Rewire {
    from: OutputPin<TypedAtConstruction>,
    target: Encoding,
    /// Passed through as they are: an image known only at runtime may already
    /// be in another encoding the input accepts.
    also_accepted: Vec<Encoding>,
}

/// The conversion `pin` needs, when it reads a colour image in an encoding it
/// does not accept. A colour value carries no encoding at runtime, so one
/// arriving in another space or alpha is refused.
fn conversion_needed(graph: &IrGraph, pin: &dyn InputPinView) -> Result<Option<Rewire>> {
    let (Some(accepts), Some(from)) = (pin.accepts(), pin.from()) else {
        return Ok(None);
    };
    let Some(simple) = pin.data_type().as_slot().and_then(|slot_type| slot_type.as_simple().cloned())
    else {
        return Ok(None);
    };
    // TODO(Slots) read what each producer's output spec declares
    // (`OutputPinSpec::produces`), following `SameAs` and `NamedBy` along the
    // wires, instead of knowing a few node kinds: a pass, a resize and a
    // conversion know theirs too, and are checked at runtime until then.
    let kind = simple.kind();
    if !matches!(kind, TypeKind::SdrColor | TypeKind::Color) {
        return Ok(None);
    }
    let is_image = simple.shape() == Shape::Image;
    let incoming = if is_image {
        produced_encoding(graph, from)?
    } else {
        Some(ColorValue::ENCODING)
    };
    let (target, also_accepted) = match accepts.conversion(kind, incoming.as_ref()) {
        EncodingConversion::Accepted => return Ok(None),
        EncodingConversion::To(target) => (target, Vec::new()),
        EncodingConversion::AtRuntime => match accepts.listed(kind) {
            Some(listed) => {
                let (&best, others) = listed.split_first().with_internal_context(|| {
                    format!("the input `{}` accepts no {kind:?} encoding", pin.name())
                })?;
                (best, others.to_vec())
            }
            None => return Err(unsupported_error!("an input whose encoding is another input's")),
        },
    };
    if is_image {
        return Ok(Some(Rewire {
            from: producer_at(graph, from)?,
            target,
            also_accepted,
        }));
    }
    match incoming {
        Some(incoming) if !incoming.has_same_space_and_alpha(&target) => Err(unsupported_error!(
            "converting a colour value from {incoming:?} to {target:?}"
        )),
        // A value's width narrows at a uniform's write, nowhere else.
        Some(_) | None => Ok(None),
    }
}

/// The producer at `from`, with the data type it declares.
fn producer_at(graph: &IrGraph, from: OutputPinAddress) -> Result<OutputPin<TypedAtConstruction>> {
    let NodeIndex(index) = from.node;
    let spec = graph
        .nodes
        .get(index)
        .internal_context("a pin wired to a node out of the graph")?
        .output_pin_specs()
        .into_iter()
        .nth(from.output)
        .internal_context("a wire from an output out of its node")?;
    Ok(OutputPin::new_typed(from, spec.data_type))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, DtnResizeImage, DtnUninitializedImage};
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::{InterpolationFilter, Operation, ResizePlacement};
    use slots::{AlphaEncoding, ColorSpace, NormalizedWidth};

    /// An image arriving in an encoding its reader accepts goes straight in;
    /// another gets a conversion, and the graph still codegens.
    #[test]
    fn a_conversion_is_inserted_only_on_a_mismatch() {
        let linear_premultiplied = Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Premultiplied,
        };
        for (arriving, converts) in [
            (linear_premultiplied, false),
            (Encoding::SRGB_U8_STRAIGHT, true),
        ] {
            let mut graph = IrGraph::new();
            let mut image = DtnUninitializedImage::new(arriving).unwrap();
            image.size.connect(graph.test_render_size_parameter());
            let image = graph.add_node(image);
            let mut resized = DtnResizeImage::new();
            resized.image.connect(image);
            resized.placement.connect(graph.add_node(DtnConstant::new(ResizePlacement::Fit)));
            resized.filter.connect(graph.add_node(DtnConstant::new(InterpolationFilter::Linear)));
            resized.target_size.connect(graph.test_render_size_parameter());
            let resized = graph.add_node(resized);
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
