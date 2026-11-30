use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::WgslComposer;
use runtime::operations::prelude::DataType;
use slots::{Encoding, Form, LeafType, SlotId, ValueType};
use utils::{Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error};

/// A ValueFunction: WGSL defining a `fn main` that takes one argument per parameter of its type's
/// form and returns what it computes. Its code reads each input by calling it by its id -
/// `radius()` for a single value, `shape(p)` for a function of `p` - and a single value wired into
/// an input is called as a constant function of it. See `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirValueFunction {
    pub label: Option<String>,
    wgsl: String,
    computed_type: ValueFunctionType,
    #[hir_node(pin_in = "pin")]
    pub(crate) inputs: Vec<ValueFunctionInput>,
}

/// An input of a ValueFunction: its pin, named after its id, and the type its code calls it as.
#[derive(Debug, Clone)]
pub(crate) struct ValueFunctionInput {
    pub(crate) pin: InputPin<TypedAtConstruction>,
    pub(crate) reads: ValueFunctionType,
}

/// What a ValueFunction computes, or what one of its inputs gives it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ValueFunctionType {
    /// The encoding its code holds the value in, which decides its WGSL type.
    pub encoding: Encoding,
    /// What it is a function of: `Form::Value` for a single value.
    pub form: Form,
}

impl ValueFunctionType {
    pub fn leaf_type(&self) -> LeafType {
        LeafType::holding(&self.encoding, self.form.clone())
    }

    pub fn data_type(&self) -> DataType {
        DataType::ValueFunction(self.leaf_type())
    }

    /// A WGSL function `name` of this type, which ignores its arguments and returns `value`.
    pub(crate) fn wgsl_function_returning(&self, name: &str, value: &str) -> Result<String> {
        let arguments = (self.parameter_wgsl_types()?.iter().enumerate())
            .map(|(index, ty)| format!("argument_{index}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        let result = wgsl_type_of(&self.encoding)?;
        Ok(format!(
            "fn {name}({arguments}) -> {result} {{ return {value}; }}"
        ))
    }

    /// Its arguments, as a function of `wgsl_function_returning` names them, passed on.
    pub(crate) fn arguments(&self) -> Result<String> {
        Ok((0..self.parameter_wgsl_types()?.len())
            .map(|index| format!("argument_{index}"))
            .collect::<Vec<_>>()
            .join(", "))
    }

    fn parameter_wgsl_types(&self) -> Result<Vec<&'static str>> {
        match &self.form {
            Form::Value => Ok(Vec::new()),
            Form::Function { parameters } => (parameters.as_slice().iter())
                .map(|parameter| parameter_wgsl_type(parameter.value_type))
                .collect(),
            Form::List => Err(unsupported_error!("a ValueFunction of a List")),
        }
    }
}

impl HirValueFunction {
    /// `wgsl` defines `fn main`, computing `computed_type`, and calls each of `inputs` by its id.
    /// Errs on two inputs of one id, and on code that does not compile or declares no `fn main`
    /// of `computed_type`'s parameters.
    pub fn new(
        wgsl: &str,
        computed_type: ValueFunctionType,
        inputs: Vec<(SlotId, ValueFunctionType)>,
    ) -> Result<Self> {
        if let Some(id) = first_duplicate(inputs.iter().map(|(id, _)| id)) {
            return Err(internal_error!(
                "a ValueFunction declares two inputs `{id}`"
            ));
        }
        let inputs = (inputs.into_iter())
            .map(|(id, reads)| ValueFunctionInput {
                pin: InputPin::new_typed(id.as_str(), reads.data_type()),
                reads,
            })
            .collect::<Vec<_>>();
        verify_main(wgsl, &computed_type, &inputs)?;
        Ok(Self {
            label: None,
            wgsl: wgsl.to_owned(),
            computed_type,
            inputs,
        })
    }

    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    pub fn computed_type(&self) -> &ValueFunctionType {
        &self.computed_type
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

/// Composes `wgsl` as a shader composing it does, each input bound to a stub of its type, and
/// verifies its `fn main` takes one argument per parameter of `computed_type`.
fn verify_main(
    wgsl: &str,
    computed_type: &ValueFunctionType,
    inputs: &[ValueFunctionInput],
) -> Result<()> {
    let mut composer = WgslComposer::new("")?;
    let stubs = (inputs.iter())
        .map(|input| {
            let zero = format!("{}()", wgsl_type_of(&input.reads.encoding)?);
            let stub = input.reads.wgsl_function_returning("stub", &zero)?;
            let stub = composer.add_part(&stub, &[])?.function("stub")?;
            Ok((input.pin.name.as_str(), stub))
        })
        .collect::<Result<Vec<_>>>()?;
    let part = composer
        .add_part(wgsl, &stubs)
        .context("checking the ValueFunction")?;
    let main = part.find_function("main").ok_or_else(|| {
        user_error!("the ValueFunction declares no `fn main`")
            .fix("declare the function it computes as `fn main`")
    })?;
    let argument_count = composer.argument_count(main);
    let parameter_count = computed_type.parameter_wgsl_types()?.len();
    if argument_count != parameter_count {
        return Err(user_error!(
            "the ValueFunction's `fn main` takes {argument_count} arguments, but it is a function of {parameter_count}"
        ));
    }
    Ok(())
}

/// The WGSL type a function's parameter of `value_type` is passed as.
// TODO(Slots) from the parameter's encoding, once lengths and positions have one (`LengthUnit`).
fn parameter_wgsl_type(value_type: ValueType) -> Result<&'static str> {
    match value_type {
        ValueType::Number
        | ValueType::Normalized
        | ValueType::SignedNormalized
        | ValueType::Length
        | ValueType::Frequency => Ok("f32"),
        ValueType::Position2D
        | ValueType::Displacement2D
        | ValueType::Size2D
        | ValueType::Direction2D
        | ValueType::Vector2 => Ok("vec2<f32>"),
        ValueType::Position3D | ValueType::Vector3 => Ok("vec3<f32>"),
        value_type => Err(unsupported_error!(
            "a function's parameter of a {value_type:?}"
        )),
    }
}

impl DynOutputNode for HirValueFunction {
    fn data_type(&self) -> DataType {
        self.computed_type.data_type()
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
