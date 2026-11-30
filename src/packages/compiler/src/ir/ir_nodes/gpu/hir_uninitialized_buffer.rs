use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::codegen::Codegen;
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{
    ConnectInto, InputPin, InputPinGroup, OutputPin, OutputPinSpec, PinType, TypedAtConstruction,
};
use runtime::buffer_element_size_in_bytes;
use runtime::operations::input_pin::InputPin as OpInputPin;
use runtime::operations::prelude::*;
use slots::{Encoding, SlotType};
use utils::{Result, internal_error};

/// A column of `element`s on the GPU, as many as `length` says, its content
/// undefined (`OpUninitializedBuffer`): for a pass writing each element it
/// uses up to a count, which a zeroed buffer would clear over its whole
/// capacity for nothing. A fresh buffer every step, which its writer holds
/// alone, whatever its length reads.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirUninitializedBuffer {
    pub label: Option<String>,
    pub element: Encoding,
    #[hir_node(pin_group)]
    pub(crate) length: BufferLengthSlot,
}

impl HirUninitializedBuffer {
    /// A column of `length` `element`s. Errs on an `element` no buffer
    /// stores.
    pub fn new(element: Encoding, length: BufferLengthSlot) -> Result<Self> {
        buffer_element_size_in_bytes(&element)?;
        Ok(Self {
            label: None,
            element,
            length,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.pin_type()).with_produces(vec![(
                slots::MemberPath::root(),
                slots::Produces::Fixed(self.element),
            )]),
        ]
    }
}

/// How many elements a fresh buffer holds, as a HirNode creating one takes
/// it (`runtime`'s `BufferLength`). Built by [`Self::like`], [`Self::count`]
/// and [`Self::elements`], each variant holding only the pin it reads.
#[derive(Debug, Clone, InputPinGroup)]
pub enum BufferLengthSlot {
    Like { like: InputPin<TypedAtConstruction> },
    Count { length: InputPin<DtyCount> },
    Elements { elements: u32 },
}

impl BufferLengthSlot {
    /// As many as the buffer `like` has capacity for, which only lends its
    /// length. Errs for a `like` that is no buffer.
    pub fn like(like: OutputPin<TypedAtConstruction>) -> Result<Self> {
        let like_type = like.pin_type();
        if (like_type.as_slot())
            .and_then(|slot_type| slot_type.column_type())
            .is_none()
        {
            return Err(internal_error!(
                "a buffer sized like a {like_type}, not a buffer"
            ));
        }
        // Only its length is read.
        let mut pin = InputPin::new_typed("like", like_type).with_part_accepts(slots::Accepts::Any);
        pin.connect(like)?;
        Ok(Self::Like { like: pin })
    }

    /// As many as `length` counts, at least one. A count only the GPU knows
    /// sizes the buffer by its capacity, and stays its length.
    pub fn count(length: impl ConnectInto<DtyCount, Output = ()>) -> Self {
        let mut pin = InputPin::new("length");
        pin.connect(length);
        Self::Count { length: pin }
    }

    pub fn elements(elements: u32) -> Self {
        Self::Elements { elements }
    }

    pub(crate) fn lower(&self, codegen: &mut Codegen<'_>) -> Result<BufferLength> {
        Ok(match self {
            Self::Like { like } => {
                BufferLength::Like(OpInputPin::new(codegen.lower_untyped_pin(like)?.from))
            }
            Self::Count { length } => BufferLength::Count(codegen.lower_pin(length)?),
            Self::Elements { elements } => BufferLength::Elements(*elements),
        })
    }
}

impl DynOutputNode for HirUninitializedBuffer {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::column_holding(&self.element)).into()
    }
}

impl TypedHirNode for HirUninitializedBuffer {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirUninitializedBuffer {
    fn into_node(self) -> IrNode {
        IrNode::UninitializedBuffer(self)
    }
}
