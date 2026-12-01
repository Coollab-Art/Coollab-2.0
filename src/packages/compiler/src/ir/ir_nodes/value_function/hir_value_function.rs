use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    FunctionSignature, NoModules, PartFunction, PartNames, SharedModuleResolver, WgslComposer,
};
use slots::{Encoding, Form, LeafType, SlotId, ValueType};
use utils::{
    Error, Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error,
};

/// A ValueFunction: WGSL defining a function, `fn main` by convention, that takes one argument per
/// parameter of its type's form and returns what it computes. Its code reads each input by calling
/// it by its id - `radius()` for a single value, `shape(p)` for a function of `p` - and a single
/// value wired into an input is called as a constant function of it. See
/// `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirValueFunction {
    pub label: Option<String>,
    wgsl: String,
    /// The name of the function of `wgsl` computing it: its other functions are its own helpers.
    function: String,
    computed_type: ValueFunctionType,
    /// What its code's imports resolve through: its holder's modules.
    modules: SharedModuleResolver,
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

    pub fn pin_type(&self) -> PinType {
        PinType::ValueFunction(self.clone())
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

    /// Each parameter's id and ValueType, in order: none for a single value.
    fn parameters(&self) -> Vec<(&str, ValueType)> {
        match &self.form {
            Form::Function { parameters } => (parameters.as_slice().iter())
                .map(|parameter| (parameter.id.as_ref(), parameter.value_type))
                .collect(),
            Form::Value | Form::List => Vec::new(),
        }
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
    /// `wgsl` defines `fn <function>`, computing `computed_type`, calls each of `inputs` by its id,
    /// and imports from the modules `modules` resolves. Errs on two inputs of one id; its code is
    /// verified only when it is composed into a shader, or by [`Self::verify`]: a naga parse with
    /// its modules, never for the UI thread to wait on.
    pub fn new(
        wgsl: &str,
        function: &str,
        computed_type: ValueFunctionType,
        inputs: Vec<(SlotId, ValueFunctionType)>,
        modules: SharedModuleResolver,
    ) -> Result<Self> {
        if let Some(id) = first_duplicate(inputs.iter().map(|(id, _)| id)) {
            return Err(internal_error!(
                "a ValueFunction declares two inputs `{id}`"
            ));
        }
        let inputs = (inputs.into_iter())
            .map(|(id, reads)| ValueFunctionInput {
                pin: InputPin::new_typed(id.as_str(), reads.pin_type()),
                reads,
            })
            .collect::<Vec<_>>();
        Ok(Self {
            label: None,
            wgsl: wgsl.to_owned(),
            function: function.to_owned(),
            computed_type,
            modules,
            inputs,
        })
    }

    /// Errs on code that does not compile, each input bound to a stub of its type, or declares no
    /// `fn <function>` of its computed type's parameters and result, naming its line in its WGSL.
    pub fn verify(&self) -> Result<()> {
        let mut composer = WgslComposer::new("")?;
        let stubs = (self.inputs.iter())
            .map(|input| {
                let zero = format!("{}()", wgsl_type_of(&input.reads.encoding)?);
                let stub = input.reads.wgsl_function_returning("stub", &zero)?;
                let stub = composer
                    .add_part(&stub, &[], &NoModules)?
                    .function("stub")?;
                Ok((input.pin.name.as_str(), stub))
            })
            .collect::<Result<Vec<_>>>()?;
        let part = composer
            .add_part(&self.wgsl, &stubs, &self.modules)
            .context("checking the ValueFunction")?;
        self.verify_signature(&composer, &part)?;
        Ok(())
    }

    /// The function computing it in `part`, its code as `composer` composed it, verified to take
    /// one argument of each parameter of its computed type, in order, and to return a value of its
    /// encoding; errs naming its line in its WGSL.
    pub(crate) fn verify_signature(
        &self,
        composer: &WgslComposer,
        part: &PartNames,
    ) -> Result<PartFunction> {
        let function = self.function.as_str();
        let found = part.find_function(function).ok_or_else(|| {
            user_error!("the code declares no `fn {function}`").fix(format!(
                "declare the function it computes as `fn {function}`"
            ))
        })?;
        verify_signature(
            composer.signature(found, &self.wgsl),
            function,
            &self.computed_type,
        )?;
        Ok(found)
    }

    pub fn wgsl(&self) -> &str {
        &self.wgsl
    }

    /// The name of the function of [`Self::wgsl`] computing it.
    pub fn function_name(&self) -> &str {
        &self.function
    }

    pub fn computed_type(&self) -> &ValueFunctionType {
        &self.computed_type
    }

    /// What its code's imports resolve through.
    pub fn modules(&self) -> &SharedModuleResolver {
        &self.modules
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

/// Verifies `signature`, of `fn <function>`, takes one argument of each parameter of
/// `computed_type`, in order, and returns a value of its encoding.
fn verify_signature(
    signature: FunctionSignature,
    function: &str,
    computed_type: &ValueFunctionType,
) -> Result<()> {
    let on_its_line = |error: Error| match signature.line {
        Some(line) => error.context(format!("line {line}: in `fn {function}`")),
        None => error.context(format!("in `fn {function}`")),
    };
    let parameters = computed_type.parameters();
    if signature.arguments.len() != parameters.len() {
        let expected = match parameters.as_slice() {
            [] => "none: it computes a single value".to_owned(),
            parameters => (parameters.iter())
                .map(|(id, value_type)| format!("`{id}`, a {}", value_type.label()))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let count = signature.arguments.len();
        return Err(on_its_line(
            user_error!(
                "it takes {count} argument{}, but its parameters are {expected}",
                utils::plural_suffix(count)
            )
            .fix("take one argument per parameter, in order"),
        ));
    }
    for (argument, (id, value_type)) in signature.arguments.iter().zip(&parameters) {
        let expected = parameter_wgsl_type(*value_type)?;
        if argument != expected {
            return Err(on_its_line(
                user_error!(
                    "it takes a `{argument}` for its parameter `{id}`, a {}",
                    value_type.label()
                )
                .fix(format!("take it as a `{expected}`")),
            ));
        }
    }
    let expected = wgsl_type_of(&computed_type.encoding)?;
    if signature.result.as_deref() != Some(expected) {
        let computed = computed_type.encoding.value_type().label();
        return Err(on_its_line(
            match &signature.result {
                Some(result) => {
                    user_error!("it returns a `{result}`, but it computes a {computed}")
                }
                None => user_error!("it returns nothing, but it computes a {computed}"),
            }
            .fix(format!("return a `{expected}`")),
        ));
    }
    Ok(())
}

/// The WGSL type a function's parameter of `value_type` is passed as.
// TODO(Slots) from the parameter's encoding, once 3D positions have one too (`LengthUnit`): 2D
// lengths and positions have a provisional one.
fn parameter_wgsl_type(value_type: ValueType) -> Result<&'static str> {
    match value_type {
        ValueType::Number
        | ValueType::Normalized
        | ValueType::SignedNormalized
        | ValueType::Length
        | ValueType::SignedDistance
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
    fn pin_type(&self) -> PinType {
        self.computed_type.pin_type()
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
