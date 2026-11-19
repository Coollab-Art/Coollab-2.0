use crate::Callee;
use crate::data_graph::{DataNode, DynOutputNode, ErasedDataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use crate::roles::forwarded_role_inputs;
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;

/// What a missing value (a file not picked yet) does: `some` runs with the
/// `Inner` value `option` holds, `none` with nothing when it holds none. Each
/// is its own compilation unit, and both return an `Output`.
#[derive(Derivative, DataNode)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
#[data_node(no_default)]
pub struct DtnMatchOption<Inner: WithDataType, Output: WithDataType + StaticPinKind> {
    pub label: Option<String>,
    pub option: InputPin<DtyOption<Inner>>,
    some: Callee,
    none: Callee,
    /// The roles its cases read, which it forwards.
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
    output: PhantomData<Output>,
}

impl<Inner: WithDataType, Output: WithDataType + StaticPinKind> DtnMatchOption<Inner, Output> {
    pub fn new(some: Box<dyn ErasedDataNode>, none: Box<dyn ErasedDataNode>) -> Self {
        let (some, none) = branches(Inner::data_type(), Output::data_type(), some, none);
        dtn_match_option_with_pins!({
            label: None,
            role_inputs: forwarded_role_inputs([&some, &none]),
            some,
            none,
            output: PhantomData,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", Output::data_type())]
    }
}

impl<Inner: WithDataType, Output: WithDataType + StaticPinKind> IntoIrNode
    for DtnMatchOption<Inner, Output>
{
    fn into_node(self) -> IrNode {
        IrNode::MatchOption(Box::new(DtnMatchOptionDyn {
            label: self.label,
            option: self.option.erase(),
            some: self.some,
            none: self.none,
            role_inputs: self.role_inputs,
            output: Output::data_type(),
        }))
    }
}

impl<Inner: WithDataType, Output: WithDataType + StaticPinKind> TypedDataNode
    for DtnMatchOption<Inner, Output>
{
    type Outputs = OutputPin<Output>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

/// The erased `MatchOption` payload stored in the graph, with `Inner` and
/// `Output` erased to runtime `DataType`s. Built via the typed
/// `DtnMatchOption`, or [`Self::new`] for an output whose type is known
/// only once built (a Table of the schema compiled).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnMatchOptionDyn {
    pub label: Option<String>,
    pub option: InputPin<TypedAtConstruction>,
    /// Takes the value `option` holds.
    some: Callee,
    none: Callee,
    pub(crate) role_inputs: Vec<InputPin<TypedAtConstruction>>,
    output: DataType,
}

impl DtnMatchOptionDyn {
    /// [`DtnMatchOption::new`], with `option` holding an `inner` and both
    /// cases giving an `output`.
    pub fn new(
        inner: DataType,
        output: DataType,
        some: Box<dyn ErasedDataNode>,
        none: Box<dyn ErasedDataNode>,
    ) -> Self {
        let option = InputPin::new_typed("option", inner.clone().optional());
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

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.output.clone())]
    }
}

impl DynOutputNode for DtnMatchOptionDyn {
    fn data_type(&self) -> DataType {
        self.output.clone()
    }
}

impl TypedDataNode for DtnMatchOptionDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnMatchOptionDyn {
    fn into_node(self) -> IrNode {
        IrNode::MatchOption(Box::new(self))
    }
}

/// The two cases of a match on an option of `inner`, each giving an
/// `output`: `some` takes the value, `none` nothing.
fn branches(
    inner: DataType,
    output: DataType,
    some: Box<dyn ErasedDataNode>,
    none: Box<dyn ErasedDataNode>,
) -> (Callee, Callee) {
    let some = Callee::body(
        "the branch run with a value",
        some,
        vec![inner],
        vec![output.clone()],
    );
    let none = Callee::body(
        "the branch run without a value",
        none,
        Vec::new(),
        vec![output],
    );
    (some, none)
}
