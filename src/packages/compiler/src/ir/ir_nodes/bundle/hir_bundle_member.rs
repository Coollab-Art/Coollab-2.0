use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{Bundle, Member, SlotId, SlotType};
use utils::{OptionExt, Result};

/// One member of a Bundle, for a pin taking it alone. Its producer may hold
/// more members than `bundle` declares: the member is found in it as
/// `connect` matched it, by role or else by id.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirBundleMember {
    pub label: Option<String>,
    pub bundle: InputPin<TypedAtConstruction>,
    member: Member,
}

impl HirBundleMember {
    /// The member `member_id` of a `bundle`. Errors when `bundle` has none
    /// of that id.
    pub fn new(bundle: Bundle, member_id: &SlotId) -> Result<Self> {
        Self::with_optional(bundle, member_id, false)
    }

    /// [`Self::new`] of a Bundle optional when `optional`: the member is
    /// optional too.
    pub fn with_optional(bundle: Bundle, member_id: &SlotId, optional: bool) -> Result<Self> {
        let member = bundle
            .members()
            .iter()
            .find(|candidate| &candidate.id == member_id)
            .with_internal_context(|| format!("the Bundle has no member `{member_id}`"))?
            .clone();
        Ok(Self {
            label: None,
            // It hands its member on as it arrives.
            bundle: InputPin::new_typed(
                "bundle",
                DataType::Slot(SlotType::Bundle { bundle, optional }),
            )
            .with_part_accepts(slots::AcceptedEncodings::Any),
            member,
        })
    }

    pub fn member(&self) -> &Member {
        &self.member
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DataOutputNode for HirBundleMember {
    fn data_type(&self) -> DataType {
        let in_optional = self
            .bundle
            .pin_type()
            .as_data_slot()
            .is_some_and(SlotType::is_optional);
        DataType::Slot(self.member.slot_type.clone().optional_if(in_optional))
    }
}

impl TypedHirNode for HirBundleMember {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirBundleMember {
    fn into_node(self) -> IrNode {
        IrNode::BundleMember(Box::new(self))
    }
}
