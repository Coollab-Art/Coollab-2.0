use crate::Callee;
use crate::callee::ForwardsRoles;
use crate::data_graph::{DataNode, DynOutputNode, ErasedDataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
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
    output: PhantomData<Output>,
}

impl<Inner: WithDataType, Output: WithDataType + StaticPinKind> DtnMatchOption<Inner, Output> {
    pub fn new(some: Box<dyn ErasedDataNode>, none: Box<dyn ErasedDataNode>) -> Self {
        dtn_match_option_with_pins!({
            label: None,
            some: Callee::body(
                "the branch run with a value",
                some,
                vec![Inner::data_type()],
                vec![Output::data_type()],
                ForwardsRoles::No,
            ),
            none: Callee::body(
                "the branch run without a value",
                none,
                Vec::new(),
                vec![Output::data_type()],
                ForwardsRoles::No,
            ),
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
/// `DtnMatchOption`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnMatchOptionDyn {
    pub label: Option<String>,
    pub option: InputPin<TypedAtConstruction>,
    /// Takes the value `option` holds.
    some: Callee,
    none: Callee,
    output: DataType,
}

impl DtnMatchOptionDyn {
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
