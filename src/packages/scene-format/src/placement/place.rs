use super::wiring::{Wire, wired_encoding, wired_slot_type};
use compiler::hir_graph::HirGraph;
use compiler::image::HirScaledImageSize;
use compiler::ir::HirStored;
use compiler::pin::{
    InputPinGroup, IntoOutputPin, OutputPin, OutputPins, PinType, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize};
use slots::{
    Arriving, Binding, Form, GridShape, InheritedRole, Interface, ResolutionScale, Role, SlotId,
    SlotPath, SlotType,
};
use std::collections::BTreeMap;
use utils::{OptionExt, Result};

/// What the host of a placement feeds into its input `id` while no wire does: a renderer's
/// particles, in a particle scene.
pub struct ImplicitInput<'a> {
    pub id: &'a SlotId,
    pub producer: OutputPin<TypedAtConstruction>,
}

/// The binding of a placement of `interface` that `wired` wires into: each generic input bound to
/// the type of what is wired into it whole - an output of a placement placed before it, and so
/// already bound, or a default function - or what `implicit` feeds into it; each generic
/// parameter its code names to the encoding its producers declare (`Interface::bind`).
pub fn binding_of(
    interface: &Interface,
    wired: &BTreeMap<SlotPath, Wire>,
    implicit: Option<&ImplicitInput>,
) -> Result<Binding> {
    let implicit_type = match implicit {
        Some(implicit) => Some((
            implicit.id,
            (implicit.producer.pin_type().slot_type())
                .internal_context("an implicit input fed no slot type")?,
        )),
        None => None,
    };
    interface.binding(None, |input| match &implicit_type {
        // The particles' Table, of no encoding of its own.
        Some((id, slot_type)) if *id == input => {
            Some(Arriving::encoding_unknown(slot_type.clone()))
        }
        _ => Some(Arriving {
            slot_type: wired_slot_type(wired, input)?,
            encoding: wired_encoding(wired, input),
            conversion: (wired.get(&SlotPath::of_slot(input.clone())))
                .and_then(|wire| wire.conversion.clone()),
        }),
    })
}

/// The graph's render size times `scale`, where `scale` is not 1.
pub fn scaled_render_size(
    graph: &mut HirGraph,
    scale: ResolutionScale,
) -> Option<OutputPin<DtyImageSize>> {
    if scale.is_one() {
        return None;
    }
    let mut size = HirScaledImageSize::new(scale);
    size.size.connect(graph.render_size());
    Some(graph.add_node(size))
}

/// Plugs each pin of `call` playing the render size with `size`: what it places renders at that
/// size, inheriting it through the role.
pub fn plug_render_size(call: &mut dyn InputPinGroup, size: OutputPin<DtyImageSize>) -> Result<()> {
    for pin in call.input_pins_mut() {
        let plays_render_size = pin
            .role()
            .and_then(Role::inherited)
            .is_some_and(|role| matches!(role, InheritedRole::RenderSize { .. }));
        if plays_render_size && pin.from().is_none() {
            pin.connect(size.into_output_pin())?;
        }
    }
    Ok(())
}

/// `outputs`, each function of a 2D position stored at `size`: what a placement at a resolution
/// scale outputs, which its readers sample at their own size.
pub fn outputs_stored_at(
    graph: &mut HirGraph,
    outputs: &OutputPins,
    size: OutputPin<DtyImageSize>,
) -> Result<OutputPins> {
    let stored = (outputs.iter())
        .map(|(name, output)| Ok((name.to_owned(), output_stored_at(graph, output, size)?)))
        .collect::<Result<_>>()?;
    Ok(OutputPins::new(stored))
}

/// Whether a function of `form` computed by a placement, or a graph, at a resolution scale of its
/// own is stored at it ([`output_stored_at`]): a function of a 2D position.
pub fn is_stored_at_a_resolution_scale(form: &Form) -> bool {
    GridShape::of_function(form) == Some(GridShape::Texture2D)
}

/// `output` stored at `size` where it is a function of a 2D position, else as it is.
pub fn output_stored_at(
    graph: &mut HirGraph,
    output: &OutputPin<TypedAtConstruction>,
    size: OutputPin<DtyImageSize>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let PinType::ValueFunction(function) = output.pin_type() else {
        return Ok(output.clone());
    };
    if !is_stored_at_a_resolution_scale(&function.form) {
        return Ok(output.clone());
    }
    let image_type = DataType::Slot(SlotType::Leaf(function.leaf_type()));
    let mut stored = HirStored::sampled_at_size(image_type, size)?;
    stored.image.connect(output.clone())?;
    Ok(graph.add_node(stored))
}
