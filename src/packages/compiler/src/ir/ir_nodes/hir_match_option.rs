use crate::Callee;
use crate::compile::BodySignature;
use crate::hir_graph::{DataOutputNode, ErasedHirNode, HirNode, TypedHirNode};
use crate::ir::{ForwardsRoles, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::roles::forwarded_role_inputs;
use runtime::operations::prelude::*;

/// What a missing value (a file not picked yet, nothing read back yet) does:
/// `some` runs with the value `option` holds, `none` with nothing when it
/// holds none - an option of a Bundle (a Table read back) by all its parts
/// at once. Each is its own compilation unit, and both return its output.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirMatchOption {
    pub label: Option<String>,
    pub option: InputPin<TypedAtConstruction>,
    /// Takes the value `option` holds.
    #[hir_node(callees)]
    some: Callee,
    #[hir_node(callees)]
    none: Callee,
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
    output: DataType,
}

impl HirMatchOption {
    /// `option` holding an `inner`, and both cases giving an `output`.
    pub fn new(
        inner: DataType,
        output: DataType,
        some: Box<dyn ErasedHirNode>,
        none: Box<dyn ErasedHirNode>,
    ) -> Self {
        // Its value is handed to its case as it arrives.
        let option = InputPin::new_typed("option", inner.clone().optional())
            .with_part_accepts(slots::AcceptedEncodings::Any);
        let (some, none) = branches(inner, output.clone(), some, none);
        Self {
            label: None,
            option,
            role_inputs: forwarded_role_inputs([&some, &none]),
            some,
            none,
            output,
        }
    }

    pub fn some(&self) -> &Callee {
        &self.some
    }

    pub fn none(&self) -> &Callee {
        &self.none
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // Whichever case ran.
        vec![
            OutputPinSpec::new("output", self.output.clone())
                .with_part_produces(|_| slots::ProducedEncoding::AtRuntime),
        ]
    }
}

impl DataOutputNode for HirMatchOption {
    fn data_type(&self) -> DataType {
        self.output.clone()
    }
}

impl TypedHirNode for HirMatchOption {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirMatchOption {
    fn into_node(self) -> IrNode {
        IrNode::MatchOption(Box::new(self))
    }
}

impl ForwardsRoles for HirMatchOption {
    fn role_inputs(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.role_inputs
    }

    fn role_inputs_mut(&mut self) -> &mut Vec<InputPin<TypedAtConstruction>> {
        &mut self.role_inputs
    }

    fn bodies(&self) -> Vec<&Callee> {
        vec![&self.some, &self.none]
    }
}

/// The two cases of a match on an option of `inner`, each giving an
/// `output`: `some` takes the value, `none` nothing.
fn branches(
    inner: DataType,
    output: DataType,
    some: Box<dyn ErasedHirNode>,
    none: Box<dyn ErasedHirNode>,
) -> (Callee, Callee) {
    let some = Callee::body(
        "the branch run with a value",
        some,
        BodySignature::plugged(vec![inner.into()], vec![output.clone()]),
    );
    let none = Callee::body(
        "the branch run without a value",
        none,
        BodySignature::plugged(Vec::new(), vec![output]),
    );
    (some, none)
}
