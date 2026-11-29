//! A ValueFunction and every one it calls, composed into the parts of one shader, its single
//! values read from a uniform block.

use crate::ir::{FunctionValue, HirValueFunction, IrGraph, IrNode, output_spec};
use crate::pin::{InputPin, OutputPin, TypedAtConstruction};
use crate::wgsl_composer::{ComposedShader, PartNames, WgslComposer, WrittenNames};
use runtime::gpu::shader_type::ShaderType;
use slots::{Encoding, Form, ValueType};
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// The struct of the uniform block a composed shader reads its single values from.
pub(crate) const UNIFORM_STRUCT: &str = "Inputs";
/// The uniform block's binding.
pub(crate) const UNIFORM_BLOCK: &str = "inputs";

/// A ValueFunction wired into a consumer's pin, and every one it calls, resolved in the graph
/// they expanded into.
pub(crate) struct FunctionShader<'a> {
    root: Called<'a>,
    values: Vec<UniformValue>,
}

/// A single value wired where a function is called: a constant function of it, its value a field
/// of the uniform block.
pub(crate) struct UniformValue {
    /// Its field, as the prelude declares it.
    pub(crate) field: String,
    pub(crate) producer: OutputPin<TypedAtConstruction>,
    /// The encoding its caller reads it in.
    pub(crate) encoding: Encoding,
}

enum Called<'a> {
    Code {
        function: &'a HirValueFunction,
        /// Each input's id, and what is wired into it.
        calls: Vec<(String, Called<'a>)>,
        /// What its caller reads it as: a function of what a constant one ignores.
        read: FunctionValue,
    },
    Constant {
        field: String,
        read: FunctionValue,
    },
}

impl<'a> FunctionShader<'a> {
    /// What is wired into `pin`, read as `read`: a ValueFunction, or a single value, called as a
    /// constant function of it.
    pub(crate) fn of(
        graph: &'a IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &FunctionValue,
    ) -> Result<Self> {
        let mut values = Vec::new();
        let root = called(graph, pin, read, &mut values)?;
        Ok(Self { root, values })
    }

    /// What its root computes: what its code declares, or what its reader reads a constant as.
    pub(crate) fn computes(&self) -> &FunctionValue {
        match &self.root {
            Called::Code { function, .. } => function.computes(),
            Called::Constant { read, .. } => read,
        }
    }

    pub(crate) fn values(&self) -> &[UniformValue] {
        &self.values
    }

    /// The shader: each function a part of it, the uniform block holding `fields` (each a name
    /// and a WGSL type) and the single values, and the entry point `entry` writes, given the
    /// written name of the root function.
    pub(crate) fn compose(
        &self,
        fields: &[(&str, &str)],
        entry: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<ComposedShader> {
        let mut members = (fields.iter())
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>();
        for value in &self.values {
            members.push(format!("{}: {}", value.field, wgsl_type(&value.encoding)?));
        }
        let prelude = if members.is_empty() {
            String::new()
        } else {
            format!(
                "struct {UNIFORM_STRUCT} {{ {} }}\n@group(0) @binding(0) var<uniform> {UNIFORM_BLOCK}: {UNIFORM_STRUCT};\n",
                members.join(", ")
            )
        };
        let mut composer = WgslComposer::new(&prelude)?;
        let (root, function) = add_parts(&mut composer, &self.root)?;
        composer.finish(|written| entry(written, written.part_item(&root, function)?))
    }
}

/// What is wired into `pin`, read as `read`, its single values pushed onto `values`.
fn called<'a>(
    graph: &'a IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &FunctionValue,
    values: &mut Vec<UniformValue>,
) -> Result<Called<'a>> {
    let address = pin.require_producer()?.address;
    let node = (graph.nodes.get(address.node.0))
        .with_internal_context(|| format!("the pin `{}` reads no IrNode", pin.name))?;
    // Typed as it produces, not as the pin reads it.
    let producer = OutputPin::new_typed(address, output_spec(&graph.nodes, address)?.data_type);
    if let IrNode::ValueFunction(function) = node {
        let calls = (function.inputs())
            .map(|(input, read)| Ok((input.name.clone(), called(graph, input, read, values)?)))
            .collect::<Result<_>>()?;
        return Ok(Called::Code {
            function,
            calls,
            read: read.clone(),
        });
    }
    let field = format!("value_{}", values.len());
    values.push(UniformValue {
        field: field.clone(),
        producer,
        encoding: read.encoding,
    });
    Ok(Called::Constant {
        field,
        read: read.clone(),
    })
}

/// The parts of `called` and of those it calls, and the name of its function.
fn add_parts(composer: &mut WgslComposer, called: &Called) -> Result<(PartNames, &'static str)> {
    match called {
        Called::Code {
            function,
            calls,
            read,
        } => {
            let mut bound = Vec::new();
            for (id, called) in calls {
                let (names, name) = add_parts(composer, called)?;
                bound.push((id.as_str(), names.function(name)?));
            }
            let code = composer.add_part(function.wgsl(), &bound)?;
            // A constant one called as a function ignores its arguments.
            if function.computes().form != Form::Value || read.form == Form::Value {
                return Ok((code, "main"));
            }
            let constant = constant_wgsl(read, "computed()")?;
            let main = code.function("main")?;
            Ok((composer.add_part(&constant, &[("computed", main)])?, "constant"))
        }
        Called::Constant { field, read } => {
            let constant = constant_wgsl(read, &format!("{UNIFORM_BLOCK}.{field}"))?;
            Ok((composer.add_part(&constant, &[])?, "constant"))
        }
    }
}

/// A function named `constant`, read as `read`, returning `value` whatever its arguments.
fn constant_wgsl(read: &FunctionValue, value: &str) -> Result<String> {
    let arguments = match &read.form {
        Form::Value => String::new(),
        Form::Function { parameters } => (parameters.as_slice().iter().enumerate())
            .map(|(index, parameter)| {
                Ok(format!(
                    "argument_{index}: {}",
                    parameter_wgsl_type(parameter.value_type)?
                ))
            })
            .collect::<Result<Vec<_>>>()?
            .join(", "),
        Form::List => return Err(unsupported_error!("a single value read as a List")),
    };
    Ok(format!(
        "fn constant({arguments}) -> {} {{ return {value}; }}",
        wgsl_type(&read.encoding)?
    ))
}

/// The WGSL type holding a value of `encoding`.
fn wgsl_type(encoding: &Encoding) -> Result<&'static str> {
    (ShaderType::of(encoding).map(ShaderType::wgsl))
        .with_internal_context(|| format!("no WGSL type holds a {encoding:?}"))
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
        value_type => Err(internal_error!(
            "a parameter of a {value_type:?} has no WGSL type yet"
        )),
    }
}
