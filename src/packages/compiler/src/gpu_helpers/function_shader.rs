//! A ValueFunction and every one it calls, composed into the parts of one shader, its single
//! values read from a uniform block.

use crate::ir::{HirValueFunction, IrGraph, IrNode, ValueFunctionType, output_spec};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, TypedAtConstruction};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{ComposedShader, PartFunction, WgslComposer, WrittenNames};
use runtime::operations::prelude::DataType;
use slots::{Encoding, Form};
use std::collections::HashMap;
use utils::{OptionExt, Result, unsupported_error};

/// The struct of the uniform block a composed shader reads its single values from.
pub(crate) const UNIFORM_STRUCT: &str = "Inputs";
/// The name of the uniform block's variable.
pub(crate) const UNIFORM_VARIABLE: &str = "inputs";

/// A ValueFunction wired into a consumer's pin, and every one it calls, resolved in the graph
/// they expanded into.
pub(crate) struct FunctionShader<'a> {
    root: Called<'a>,
    uniform_values: Vec<UniformValue>,
}

/// A single value wired where a function is called: a constant function of it, its value a field
/// of the uniform block.
#[derive(Clone)]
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
        bound_functions: Vec<(String, Called<'a>)>,
        /// The type its caller reads it as, which differs from what it computes only when a
        /// single value is called as a function, whose arguments it then ignores.
        read: ValueFunctionType,
    },
    /// A single value called as a constant function of what its caller passes: a field of the
    /// uniform block.
    Constant {
        field: String,
        read: ValueFunctionType,
    },
}

impl Called<'_> {
    fn read(&self) -> &ValueFunctionType {
        match self {
            Called::Code { read, .. } | Called::Constant { read, .. } => read,
        }
    }
}

impl<'a> FunctionShader<'a> {
    /// What is wired into `pin`, called as a function of `form`: a ValueFunction, or a single
    /// value, called as a constant function of it, read in the encoding `constant_encoding` gives.
    pub(crate) fn of(
        graph: &'a IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        form: &Form,
        constant_encoding: impl FnOnce() -> Result<Encoding>,
    ) -> Result<Self> {
        let mut uniforms = Uniforms::default();
        let root = match wired_into(graph, pin)? {
            Wired::Code(function) => {
                let read = ValueFunctionType {
                    encoding: function.computed_type().encoding,
                    form: form.clone(),
                };
                code_tree(graph, function, read, &mut uniforms)?
            }
            Wired::Value(producer) => {
                let read = ValueFunctionType {
                    encoding: constant_encoding()?,
                    form: form.clone(),
                };
                uniforms.constant(producer, read)
            }
        };
        Ok(Self {
            root,
            uniform_values: uniforms.values,
        })
    }

    /// The encoding its root computes.
    pub(crate) fn encoding(&self) -> Encoding {
        self.root.read().encoding
    }

    pub(crate) fn uniform_values(&self) -> &[UniformValue] {
        &self.uniform_values
    }

    /// The shader: each function a part of it, the uniform block holding `consumer_fields` (each
    /// a name and a WGSL type) and the single values, and the entry point `entry` writes, given
    /// the written name of the root function.
    pub(crate) fn compose(
        &self,
        consumer_fields: &[(&str, &str)],
        entry: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<ComposedShader> {
        let mut members = (consumer_fields.iter())
            .map(|(name, ty)| format!("{name}: {ty}"))
            .collect::<Vec<_>>();
        for value in &self.uniform_values {
            members.push(format!(
                "{}: {}",
                value.field,
                wgsl_type_of(&value.encoding)?
            ));
        }
        let prelude = if members.is_empty() {
            String::new()
        } else {
            format!(
                "struct {UNIFORM_STRUCT} {{ {} }}\n@group(0) @binding(0) var<uniform> {UNIFORM_VARIABLE}: {UNIFORM_STRUCT};\n",
                members.join(", ")
            )
        };
        let mut composer = WgslComposer::new(&prelude)?;
        let root = add_parts(&mut composer, &self.root)?;
        composer.finish(|written| entry(written, written.function(root)?))
    }
}

/// What a pin is wired to, as a ValueFunction calls it.
enum Wired<'a> {
    Code(&'a HirValueFunction),
    /// A single value, typed as it produces, not as the pin reads it.
    Value(OutputPin<TypedAtConstruction>),
}

fn wired_into<'a>(graph: &'a IrGraph, pin: &InputPin<TypedAtConstruction>) -> Result<Wired<'a>> {
    let address = pin.require_producer()?.address;
    let node = (graph.nodes.get(address.node.0))
        .with_internal_context(|| format!("the pin `{}` reads no IrNode", pin.name))?;
    if let IrNode::ValueFunction(function) = node {
        return Ok(Wired::Code(function));
    }
    let data_type = output_spec(&graph.nodes, address)?.data_type;
    if let DataType::ValueFunction(_) = data_type {
        return Err(unsupported_error!(
            "calling the {data_type} wired into `{}`, which no ValueFunction computes",
            pin.name
        ));
    }
    Ok(Wired::Value(OutputPin::new_typed(address, data_type)))
}

/// `function` read as `read`, and what is wired into each of its inputs, its single values held
/// by `uniforms`.
fn code_tree<'a>(
    graph: &'a IrGraph,
    function: &'a HirValueFunction,
    read: ValueFunctionType,
    uniforms: &mut Uniforms,
) -> Result<Called<'a>> {
    let bound_functions = (function.inputs.iter())
        .map(|input| {
            let called = call_tree(graph, &input.pin, &input.reads, uniforms)?;
            Ok((input.pin.name.clone(), called))
        })
        .collect::<Result<_>>()?;
    Ok(Called::Code {
        function,
        bound_functions,
        read,
    })
}

/// What is wired into `pin`, read as `read`.
fn call_tree<'a>(
    graph: &'a IrGraph,
    pin: &InputPin<TypedAtConstruction>,
    read: &ValueFunctionType,
    uniforms: &mut Uniforms,
) -> Result<Called<'a>> {
    match wired_into(graph, pin)? {
        Wired::Code(function) => {
            let computed = function.computed_type().encoding;
            // TODO(Compiler) convert what a ValueFunction computes into what its caller reads.
            if computed != read.encoding {
                return Err(unsupported_error!(
                    "calling a ValueFunction computing a {computed:?} from `{}`, which reads a {:?}",
                    pin.name,
                    read.encoding
                ));
            }
            code_tree(graph, function, read.clone(), uniforms)
        }
        Wired::Value(producer) => Ok(uniforms.constant(producer, read.clone())),
    }
}

/// The single values a shader reads from its uniform block.
#[derive(Default)]
struct Uniforms {
    values: Vec<UniformValue>,
    /// By producer and the encoding it is read in: one producer wired into several inputs is one
    /// field.
    fields: HashMap<(OutputPinAddress, Encoding), String>,
}

impl Uniforms {
    /// A constant function of `producer`, read as `read`.
    fn constant(
        &mut self,
        producer: OutputPin<TypedAtConstruction>,
        read: ValueFunctionType,
    ) -> Called<'static> {
        let key = (producer.address, read.encoding);
        let field = match self.fields.get(&key) {
            Some(field) => field.clone(),
            None => {
                let field = format!("value_{}", self.values.len());
                self.values.push(UniformValue {
                    field: field.clone(),
                    producer,
                    encoding: read.encoding,
                });
                self.fields.insert(key, field.clone());
                field
            }
        };
        Called::Constant { field, read }
    }
}

/// The parts of `called` and of those it calls, and its function.
fn add_parts(composer: &mut WgslComposer, called: &Called) -> Result<PartFunction> {
    match called {
        Called::Code {
            function,
            bound_functions,
            read,
        } => {
            let bound = (bound_functions.iter())
                .map(|(id, called)| Ok((id.as_str(), add_parts(composer, called)?)))
                .collect::<Result<Vec<_>>>()?;
            let main = composer
                .add_part(function.wgsl(), &bound)?
                .function("main")?;
            let computed = function.computed_type();
            // A constant one called as a function ignores its arguments.
            if computed.form != Form::Value || read.form == Form::Value {
                return Ok(main);
            }
            let wrapper = ValueFunctionType {
                encoding: computed.encoding,
                form: read.form.clone(),
            }
            .wgsl_function_returning("constant", |_| "computed()".to_owned())?;
            composer
                .add_part(&wrapper, &[("computed", main)])?
                .function("constant")
        }
        Called::Constant { field, read } => {
            let constant = read
                .wgsl_function_returning("constant", |_| format!("{UNIFORM_VARIABLE}.{field}"))?;
            composer.add_part(&constant, &[])?.function("constant")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HirConstant;
    use crate::pin::InputPinGroup;
    use slots::prelude::NumberValue;
    use slots::{FloatWidth, SlotId};
    use utils::internal_error;

    const NUMBER: Encoding = Encoding::Number(FloatWidth::F32);

    #[test]
    fn a_value_wired_into_two_inputs_is_one_field() {
        let mut graph = IrGraph::new();
        let value = graph.add_node(HirConstant::new(NumberValue(0.5)));
        let single = ValueFunctionType {
            encoding: NUMBER,
            form: Form::Value,
        };
        let sum = {
            let mut sum = HirValueFunction::new(
                "fn main(p: vec2f) -> f32 { return a() + b(); }",
                ValueFunctionType {
                    encoding: NUMBER,
                    form: Form::IMAGE,
                },
                vec![
                    (SlotId::new("a").unwrap(), single.clone()),
                    (SlotId::new("b").unwrap(), single),
                ],
            )
            .unwrap();
            sum.input_pin("a").unwrap().connect(value).unwrap();
            sum.input_pin("b").unwrap().connect(value).unwrap();
            graph.add_node(sum)
        };
        let mut pin = InputPin::new_typed("function", sum.data_type());
        pin.connect(sum).unwrap();
        let shader = FunctionShader::of(&graph, &pin, &Form::IMAGE, || {
            Err(internal_error!("the root is a ValueFunction"))
        })
        .unwrap();
        assert_eq!(shader.uniform_values().len(), 1);
    }
}
