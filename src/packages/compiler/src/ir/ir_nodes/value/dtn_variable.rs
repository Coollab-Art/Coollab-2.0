use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinAddress, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;
use variables::prelude::{NamedVariable, VariableId};

/// Where the variable a `DtnVariable` reads comes from. The declaration rides on
/// the node that reads it, so `codegen` emits both the `Source::Variable` and the
/// declaration into the same `Function` - which is what lets a *gated*
/// compilation unit declare variables at all.
/// See `138-Variable Declarations on Nodes.md`.
#[derive(Debug, Clone)]
pub enum VariableOrigin {
    /// This node introduces the variable: its unit's function declares it, and the
    /// app seeds the blackboard from that declaration. A source materializes on
    /// reference, so a node nobody reads declares nothing - a variable exists
    /// because something consumes it.
    ///
    /// Boxed because a `NamedVariable` holds a `ValueWithMetadata`, whose
    /// largest variant is two `DMat4`s - carrying that inline would make every
    /// `Ambient` origin pay for it too.
    Declared(Box<NamedVariable>),
    /// Reads a variable the app already provides - the system variables
    /// (`/Exposed/date`, `/Exposed/frame_index`, ...), which nothing in a graph
    /// declares.
    Ambient,
}

/// The erased `Variable` payload stored in the graph. `data_type` is the type the
/// consumer expects; a runtime type mismatch is reported at resolution, not here.
/// Built via the typed `DtnVariable<T>`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnVariableDyn {
    pub id: VariableId,
    pub data_type: DataType,
    pub origin: VariableOrigin,
}

impl DtnVariableDyn {
    /// A read that also declares the variable it reads.
    pub fn declared(id: VariableId, data_type: DataType, variable: NamedVariable) -> Self {
        Self {
            id,
            data_type,
            origin: VariableOrigin::Declared(Box::new(variable)),
        }
    }

    /// A read of a variable the app already provides.
    pub fn ambient(id: VariableId, data_type: DataType) -> Self {
        Self {
            id,
            data_type,
            origin: VariableOrigin::Ambient,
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
        let data_type = self.data_type.clone();
        let index = graph.add_erased_node(IrNode::Variable(self));
        OutputPin::new_typed(OutputPinAddress::new(index), data_type)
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
    pub origin: VariableOrigin,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> DtnVariable<T> {
    /// Read a variable this node also introduces - the common case, a value
    /// handed to the user.
    pub fn new(id: VariableId, variable: NamedVariable) -> Self {
        Self {
            id,
            origin: VariableOrigin::Declared(Box::new(variable)),
            data_type: PhantomData,
        }
    }

    /// Read a variable the app already provides (a system variable).
    pub fn new_ambient(id: VariableId) -> Self {
        Self {
            id,
            origin: VariableOrigin::Ambient,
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
            origin: self.origin,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnVariable<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.add_erased_node(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
