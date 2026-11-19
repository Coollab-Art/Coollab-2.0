use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::Role;
use std::marker::PhantomData;

/// The erased parameter stored in the graph: what the caller passes at
/// `index`. `data_type` is what the parent wires (Image for a subgraph image
/// input, a value for a `DtnMatchOption` case); `role`, the part it plays, by
/// which the driver fills the entry function's. A Bundle is one parameter
/// per simple part (`SlotType::leaves`), from `index` on. Built via the typed
/// `DtnParameter<T>`, or a `DataGraph`'s role parameters.
#[derive(Debug, Clone, DataNode)]
pub struct DtnParameterDyn {
    pub index: usize,
    pub data_type: DataType,
    pub role: Option<Role>,
}

impl DtnParameterDyn {
    pub fn new(index: usize, data_type: DataType) -> Self {
        Self {
            index,
            data_type,
            role: None,
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type.clone())]
    }
}

/// Goes into either graph with a plain `add_node`, like every other node - the
/// typed `DtnParameter<T>` is the statically-known form of the same thing.
impl TypedDataNode for DtnParameterDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnParameterDyn {
    fn into_node(self) -> IrNode {
        IrNode::Parameter(self)
    }
}

impl DynOutputNode for DtnParameterDyn {
    fn data_type(&self) -> DataType {
        self.data_type.clone()
    }
}

/// Supplied by the enclosing context (a transition its Switcher calls, a
/// `DtnMatchOption` case). The data type `T` is what the parent wires at this index.
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
pub struct DtnParameter<T: WithDataType> {
    pub index: usize,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> DtnParameter<T> {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            data_type: PhantomData,
        }
    }
}

/// No inputs, one output typed by `T` - the same `T::data_type()`
/// `into_node` bakes into the erased payload.
impl<T: WithDataType> DtnParameter<T> {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::data_type())]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnParameter<T> {
    fn into_node(self) -> IrNode {
        IrNode::Parameter(DtnParameterDyn::new(self.index, T::data_type()))
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnParameter<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
