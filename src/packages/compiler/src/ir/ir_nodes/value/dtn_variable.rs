use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;
use variables::prelude::{NamedVariable, VariableId};

/// The erased `Variable` payload stored in the graph. `data_type` is the type the
/// consumer expects; a runtime type mismatch is reported at resolution, not here.
/// Built via the typed `DtnVariable<T>`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnVariableDyn {
    pub id: VariableId,
    pub data_type: DataType,
    /// The variable it reads, which it declares: the declaration rides on the
    /// node reading it, so `codegen` emits both the `Operand::Variable` and the
    /// declaration into the same `Function` - which is what lets a *gated*
    /// compilation unit declare variables at all. A source materializes on
    /// reference, so a node nobody reads declares nothing. Boxed: a
    /// `ValueWithMetadata`'s largest variant is two `DMat4`s. See
    /// `138-Variable Declarations on Nodes.md`.
    pub variable: Box<NamedVariable>,
}

impl DtnVariableDyn {
    /// A read that also declares the variable it reads.
    pub fn declared(id: VariableId, data_type: DataType, variable: NamedVariable) -> Self {
        Self {
            id,
            data_type,
            variable: Box::new(variable),
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type.clone())]
    }
}

/// Goes into either graph with a plain `add_node`, like every other node - the
/// typed `DtnVariable<T>` is the statically-known form of the same thing.
impl TypedDataNode for DtnVariableDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnVariableDyn {
    fn into_node(self) -> IrNode {
        IrNode::Variable(self)
    }
}

impl DynOutputNode for DtnVariableDyn {
    fn data_type(&self) -> DataType {
        self.data_type.clone()
    }
}

/// Reads the current value of a blackboard variable. The data type `T` is the
/// type the consumer expects (checked against the real value at resolution).
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
pub struct DtnVariable<T: WithDataType> {
    pub id: VariableId,
    /// See `DtnVariableDyn::variable`.
    pub variable: Box<NamedVariable>,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> DtnVariable<T> {
    /// Read a variable this node also introduces: a value handed to the
    /// user.
    pub fn new(id: VariableId, variable: NamedVariable) -> Self {
        Self {
            id,
            variable: Box::new(variable),
            data_type: PhantomData,
        }
    }
}

/// A source: no inputs, one output typed by `T` - the same `T::data_type()`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DtnVariable<T> {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::data_type())]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnVariable<T> {
    fn into_node(self) -> IrNode {
        IrNode::Variable(DtnVariableDyn {
            id: self.id,
            data_type: T::data_type(),
            variable: self.variable,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnVariable<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
