use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{Encoding, Form, LeafType, SlotId};
use utils::{Result, first_duplicate, internal_error};

/// Code computing a value at the point its consumer passes - a ValueFunction: a WGSL `fn main`
/// taking one argument per parameter of its form and returning what it computes, which a
/// consumer's shader calls (`HirBake`). It runs nowhere of its own: its consumer splices it, and
/// the ValueFunctions it calls, into its own shader when it expands, so it lowers to nothing.
///
/// Its code reads each input by calling it by its id: `radius()` for a single value, `shape(p)`
/// for a function of `p`. Each is a pin taking a ValueFunction, or a single value, which its
/// consumer calls as a constant function of it, a uniform. See
/// `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirValueFunction {
    pub label: Option<String>,
    wgsl: String,
    computes: FunctionValue,
    /// One per input, named after it.
    pub(crate) inputs: Vec<InputPin<TypedAtConstruction>>,
    /// What each of `inputs` gives, in its order.
    declared: Vec<FunctionValue>,
}

/// What a ValueFunction computes, or what one of its inputs gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionValue {
    /// In the encoding its code holds it in, which says its WGSL type.
    pub encoding: Encoding,
    /// What it is a function of: `Form::Value` for a single value.
    pub form: Form,
}

impl FunctionValue {
    pub fn value_type(&self) -> LeafType {
        LeafType::storing(&self.encoding, self.form.clone())
    }

    pub fn data_type(&self) -> DataType {
        DataType::ValueFunction(self.value_type())
    }
}

impl HirValueFunction {
    /// `wgsl` defines `fn main`, computing `computes`, and calls each of `inputs` by its id. Errs
    /// on two inputs of one id.
    pub fn new(
        wgsl: &str,
        computes: FunctionValue,
        inputs: Vec<(SlotId, FunctionValue)>,
    ) -> Result<Self> {
        if let Some(id) = first_duplicate(inputs.iter().map(|(id, _)| id)) {
            return Err(internal_error!("a ValueFunction declares two inputs `{id}`"));
        }
        let (pins, declared) = (inputs.into_iter())
            .map(|(id, input)| (InputPin::new_typed(id.as_str(), input.data_type()), input))
            .unzip();
        Ok(Self {
            label: None,
            wgsl: wgsl.to_owned(),
            computes,
            inputs: pins,
            declared,
        })
    }

    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    pub fn computes(&self) -> &FunctionValue {
        &self.computes
    }

    /// Each input's pin, with what it gives.
    pub(crate) fn inputs(
        &self,
    ) -> impl Iterator<Item = (&InputPin<TypedAtConstruction>, &FunctionValue)> {
        self.inputs.iter().zip(&self.declared)
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for HirValueFunction {
    fn data_type(&self) -> DataType {
        self.computes.data_type()
    }
}

impl TypedHirNode for HirValueFunction {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirValueFunction {
    fn into_node(self) -> IrNode {
        IrNode::ValueFunction(Box::new(self))
    }
}
