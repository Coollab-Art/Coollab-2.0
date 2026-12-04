use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    FunctionSignature, NoModules, PartFunction, PartNames, SharedModuleResolver, WgslComposer,
};
use slots::{
    Application, Encoding, Form, LeafType, Parameter, Parameters, SlotId, ValueType,
    application_of_types, placed_output,
};
use utils::{
    Error, OptionExt, Result, ResultExt, first_duplicate, internal_error, unsupported_error,
    user_error,
};

/// A ValueFunction: WGSL defining a function, `fn main` by convention, whose signature is the type
/// it declares it computes - one argument per parameter - and that returns what it computes. Its
/// code reads each input by calling it by its id - `radius()` for a single value, `shape(p)` for a
/// function of `p` - and a single value wired into an input is called as a constant function of
/// it. A function wired where it reads one value is applied by type ([`Self::apply`]): lifted,
/// read at the point it is evaluated at, or called at the value of a role input by the domain
/// rule. Passed as a function of its role inputs ([`Self::passed_as_function`]), it reads them
/// from its arguments. See `307-ValueFunctions in the Compiler.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirValueFunction {
    pub label: Option<String>,
    wgsl: String,
    /// The name of the function of `wgsl` computing it: its other functions are its own helpers.
    function: String,
    /// What its function's signature declares it computes.
    declared_type: ValueFunctionType,
    /// What it computes where it is placed: what it declares, over the parameters of what is
    /// lifted into its inputs, or the function its domain input is called as.
    computed_type: ValueFunctionType,
    /// What its code's imports resolve through: its holder's modules.
    modules: SharedModuleResolver,
    #[hir_node(pin_in = "pin")]
    pub(crate) inputs: Vec<ValueFunctionInput>,
    /// The role inputs its code reads from its own arguments, in order: those of a ValueFunction
    /// passed as a function of them, none otherwise.
    pub(crate) arguments: Vec<FunctionArgument>,
}

/// An input of a ValueFunction: its pin, named after its id and of the type of what is wired into
/// it, the type its code calls it as, and how its code reads what is wired.
#[derive(Debug, Clone)]
pub(crate) struct ValueFunctionInput {
    pub(crate) pin: InputPin<TypedAtConstruction>,
    pub(crate) reads: ValueFunctionType,
    /// Whether it plays an archetype's input part: what the domain rule applies to, and what a
    /// ValueFunction passed as a function takes as its arguments.
    pub(crate) plays_an_input_part: bool,
    pub(crate) application: Application,
}

/// A role input a ValueFunction passed as a function reads from its argument.
#[derive(Debug, Clone)]
pub(crate) struct FunctionArgument {
    pub(crate) id: String,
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

    /// A function of `leaf` held as a shader works on its ValueType: a colour in linear light, its
    /// alpha premultiplied - what a function called by the domain rule is read as, whatever
    /// computes it.
    pub fn working(leaf: &LeafType) -> Result<Self> {
        let value_type = *leaf.value_type();
        let encoding = if value_type == ValueType::Color {
            Encoding::linear_float_color(leaf.working_alpha())
        } else {
            Encoding::of_shader_value(value_type)
                .ok_or_else(|| unsupported_error!("a function computing a {value_type:?}"))?
        };
        Ok(Self {
            encoding,
            form: leaf.form().clone(),
        })
    }

    /// A WGSL function `name` of this type, which ignores its arguments and returns `value`.
    pub(crate) fn wgsl_function_returning(&self, name: &str, value: &str) -> Result<String> {
        self.wgsl_function(name, &format!("return {value};"))
    }

    /// A WGSL function `name` of this type, its arguments named as [`Self::arguments`] names them,
    /// whose body is `body`.
    pub(crate) fn wgsl_function(&self, name: &str, body: &str) -> Result<String> {
        let arguments = (self.parameter_wgsl_types()?.iter().enumerate())
            .map(|(index, ty)| format!("argument_{index}: {ty}"))
            .collect::<Vec<_>>()
            .join(", ");
        let result = wgsl_type_of(&self.encoding)?;
        Ok(format!("fn {name}({arguments}) -> {result} {{ {body} }}"))
    }

    /// Its arguments, as a function of `wgsl_function_returning` names them, passed on.
    pub(crate) fn arguments(&self) -> Result<String> {
        Ok((0..self.parameter_wgsl_types()?.len())
            .map(|index| format!("argument_{index}"))
            .collect::<Vec<_>>()
            .join(", "))
    }

    /// Each parameter's ValueType, in order: none for a single value.
    pub(crate) fn parameter_value_types(&self) -> Vec<ValueType> {
        self.parameters()
            .into_iter()
            .map(|(_, value_type)| value_type)
            .collect()
    }

    /// Each parameter's id and ValueType, in order: none for a single value.
    pub(crate) fn parameters(&self) -> Vec<(&str, ValueType)> {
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
    /// `wgsl` defines `fn <function>`, computing `declared_type`, calls each of `inputs` by its id,
    /// and imports from the modules `modules` resolves. Errs on two inputs of one id; its code is
    /// verified only when it is composed into a shader, or by [`Self::verify`]: a naga parse with
    /// its modules, never for the UI thread to wait on.
    pub fn new(
        wgsl: &str,
        function: &str,
        declared_type: ValueFunctionType,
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
                plays_an_input_part: false,
                application: Application::Direct,
            })
            .collect::<Vec<_>>();
        Ok(Self {
            label: None,
            wgsl: wgsl.to_owned(),
            function: function.to_owned(),
            computed_type: declared_type.clone(),
            declared_type,
            modules,
            inputs,
            arguments: Vec::new(),
        })
    }

    /// It, its inputs `role_inputs` playing an archetype's input part: those the domain rule
    /// applies to, and its arguments once passed as a function. An internal error naming one it
    /// has not.
    pub fn with_role_inputs(mut self, role_inputs: &[&str]) -> Result<Self> {
        for id in role_inputs {
            self.input_mut(id)?.plays_an_input_part = true;
        }
        Ok(self)
    }

    /// Reads what is wired into its input `input`, of `wired`, as [`application_of_types`] applies
    /// it: as it is, lifted - its pin then a function of the lifted one's parameters, which become
    /// its own - or by the domain rule, its pin then the function called, which it becomes. What
    /// it computes is placed again ([`placed_output`]). A user error where the parameters do not
    /// merge, or two inputs are read by the domain rule.
    pub fn apply(&mut self, input: &str, wired: &LeafType) -> Result<()> {
        let slot = self.input_mut(input)?;
        let application =
            application_of_types(&slot.reads.leaf_type(), slot.plays_an_input_part, wired);
        let pin_type = match application {
            Application::Direct => return Ok(()),
            Application::Lifted => ValueFunctionType {
                encoding: slot.reads.encoding,
                form: wired.form().clone(),
            },
            Application::Domain => ValueFunctionType::working(wired)?,
            Application::AsFunction => {
                return Err(internal_error!(
                    "a ValueFunction passed as a function is wired into `{input}`, which takes one value"
                ));
            }
        };
        slot.pin = InputPin::new_typed(input, pin_type.pin_type());
        slot.application = application;
        self.computed_type = self.placed_type()?;
        Ok(())
    }

    /// What it computes once its inputs are applied as they are.
    fn placed_type(&self) -> Result<ValueFunctionType> {
        let applied: Vec<(SlotId, Application, LeafType)> = (self.inputs.iter())
            .filter(|input| input.application != Application::Direct)
            .map(|input| {
                let pin_type = input.pin.pin_type();
                let PinType::ValueFunction(function) = &pin_type else {
                    return Err(internal_error!("the input `{}` reads data", input.pin.name));
                };
                Ok((
                    SlotId::new(&input.pin.name)?,
                    input.application,
                    function.leaf_type(),
                ))
            })
            .collect::<Result<_>>()?;
        let applied_refs: Vec<(&SlotId, Application, &LeafType)> = (applied.iter())
            .map(|(id, application, leaf)| (id, *application, leaf))
            .collect();
        let placed = placed_output(&self.declared_type.leaf_type(), &applied_refs)?;
        let encoding = match self.domain_input() {
            Some(input) => input.reads_wired()?.encoding,
            None => self.declared_type.encoding,
        };
        Ok(ValueFunctionType {
            encoding,
            form: placed.form().clone(),
        })
    }

    /// It passed as the function of its role inputs it computes: their types, in order, to what
    /// it declares, read from its arguments. A user error where it is no single value, has no role
    /// input, or one is a function or applies a function wired into it.
    pub fn passed_as_function(&self) -> Result<Self> {
        if self.declared_type.form != Form::Value {
            return Err(user_error!(
                "it is a function of its own parameters, so it is passed as it is"
            ));
        }
        let mut passed = self.clone();
        let (roles, inputs): (Vec<_>, Vec<_>) =
            (passed.inputs.into_iter()).partition(|input| input.plays_an_input_part);
        passed.inputs = inputs;
        if roles.is_empty() {
            return Err(user_error!("it has no role input to be a function of"));
        }
        if let Some(applied) =
            (passed.inputs.iter()).find(|input| input.application != Application::Direct)
        {
            return Err(user_error!(
                "its input `{}` applies a function wired into it",
                applied.pin.name
            ));
        }
        for role in &roles {
            if role.reads.form != Form::Value || role.application != Application::Direct {
                return Err(user_error!(
                    "its role input `{}` is a function, or applies one wired into it",
                    role.pin.name
                ));
            }
        }
        let parameters = (roles.iter())
            .map(|role| Parameter {
                id: role.pin.name.clone().into(),
                value_type: role.reads.encoding.value_type(),
            })
            .collect();
        passed.arguments = (roles.into_iter())
            .map(|role| FunctionArgument {
                id: role.pin.name,
                reads: role.reads,
            })
            .collect();
        passed.computed_type = ValueFunctionType {
            encoding: self.declared_type.encoding,
            form: Form::Function {
                parameters: Parameters::new(parameters)?,
            },
        };
        Ok(passed)
    }

    /// Errs on code that does not compile, each input bound to a stub of its type, or declares no
    /// `fn <function>` of its declared type's parameters and result, naming its line in its WGSL.
    pub fn verify(&self) -> Result<()> {
        let mut composer = WgslComposer::new("")?;
        let reads = (self.inputs.iter())
            .map(|input| (input.pin.name.as_str(), &input.reads))
            .chain((self.arguments.iter()).map(|argument| (argument.id.as_str(), &argument.reads)));
        let stubs = reads
            .map(|(id, reads)| {
                let zero = format!("{}()", wgsl_type_of(&reads.encoding)?);
                let stub = reads.wgsl_function_returning("stub", &zero)?;
                let stub = composer
                    .add_part(&stub, &[], &NoModules)?
                    .function("stub")?;
                Ok((id, stub))
            })
            .collect::<Result<Vec<_>>>()?;
        let part = composer
            .add_part(&self.wgsl, &stubs, &self.modules)
            .context("checking the ValueFunction")?;
        self.verify_signature(&composer, &part)?;
        Ok(())
    }

    /// The function computing it in `part`, its code as `composer` composed it, verified to take
    /// one argument of each parameter of its declared type, in order and named after it, and to
    /// return a value of its encoding; errs naming its line in its WGSL.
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
            &self.declared_type,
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

    /// What it computes where it is placed.
    pub fn computed_type(&self) -> &ValueFunctionType {
        &self.computed_type
    }

    /// What its function's signature declares it computes.
    pub fn declared_type(&self) -> &ValueFunctionType {
        &self.declared_type
    }

    /// What its code's imports resolve through.
    pub fn modules(&self) -> &SharedModuleResolver {
        &self.modules
    }

    /// Its input read by the domain rule, if any.
    pub(crate) fn domain_input(&self) -> Option<&ValueFunctionInput> {
        (self.inputs.iter()).find(|input| input.application == Application::Domain)
    }

    fn input_mut(&mut self, id: &str) -> Result<&mut ValueFunctionInput> {
        (self.inputs.iter_mut())
            .find(|input| input.pin.name == id)
            .with_internal_context(|| format!("the ValueFunction has no input `{id}`"))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

impl ValueFunctionInput {
    /// The type of what is wired into it, as its pin reads it.
    pub(crate) fn reads_wired(&self) -> Result<ValueFunctionType> {
        match self.pin.pin_type() {
            PinType::ValueFunction(function) => Ok(function),
            PinType::Data(_) => Err(internal_error!("the input `{}` reads data", self.pin.name)),
        }
    }
}

/// Verifies `signature`, of `fn <function>`, takes one argument of each parameter of
/// `declared_type`, in order and named after it, and returns a value of its encoding.
fn verify_signature(
    signature: FunctionSignature,
    function: &str,
    declared_type: &ValueFunctionType,
) -> Result<()> {
    let on_its_line = |error: Error| match signature.line {
        Some(line) => error.context(format!("line {line}: in `fn {function}`")),
        None => error.context(format!("in `fn {function}`")),
    };
    let parameters = declared_type.parameters();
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
            .fix("take one argument per parameter its output's type declares, in order"),
        ));
    }
    let arguments = signature.arguments.iter().zip(&signature.argument_names);
    for ((argument, name), (id, value_type)) in arguments.zip(&parameters) {
        if name != id {
            return Err(on_its_line(
                user_error!(
                    "it takes `{name}` where its output's type declares the parameter `{id}`"
                )
                .fix(format!("name it `{id}`, or declare the parameter `{name}`")),
            ));
        }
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
    let expected = wgsl_type_of(&declared_type.encoding)?;
    if signature.result.as_deref() != Some(expected) {
        let computed = declared_type.encoding.value_type().label();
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
pub(crate) fn parameter_wgsl_type(value_type: ValueType) -> Result<&'static str> {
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
