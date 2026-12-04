//! A ValueFunction and every one it calls, composed into the parts of one shader, its single
//! values read from a uniform block.

use crate::ir::{
    HirValueFunction, IrGraph, IrNode, ValueFunctionInput, ValueFunctionType, argument_name,
    output_spec, parameter_wgsl_type,
};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, PinType, TypedAtConstruction};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{
    ComposedShader, NoModules, PartFunction, PartNames, WgslComposer, WrittenNames,
};
use runtime::gpu::encoding_conversion::EncodingConversion;
use runtime::gpu::texel_conversion::{encoding_conversion_wgsl, value_conversion_wgsl};
use slots::{AlphaEncoding, Application, Encoding, Form, ValueType, ValueTypeStep};
use std::collections::HashMap;
use utils::{OptionExt, Result, unsupported_error};

/// The struct of the uniform block a composed shader reads its single values from.
pub(crate) const UNIFORM_STRUCT: &str = "Inputs";
/// The name of the uniform block's variable.
pub(crate) const UNIFORM_VARIABLE: &str = "inputs";

/// A ValueFunction wired into a consumer's pin, and every one it calls, resolved in the graph
/// they expanded into.
pub(crate) struct FunctionShader<'a> {
    /// Each one called, after those it calls: once per producer and type it is read as, however
    /// many call it.
    calls: Vec<Called<'a>>,
    /// The root's index in `calls`.
    root: usize,
    uniform_values: Vec<UniformValue>,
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
        /// Each input's id, and the index of what is wired into it in `FunctionShader::calls`.
        bound_functions: Vec<(String, usize)>,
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

impl<'a> FunctionShader<'a> {
    /// What is wired into `pin`, called as `read`: a ValueFunction, converted to its ValueType
    /// and its encoding where it computes others (`encoding_read_as`: a shape drawn), or a single
    /// value, called as a constant function of it.
    pub(crate) fn of(
        graph: &'a IrGraph,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> Result<Self> {
        let mut calls = Calls {
            graph,
            calls: Vec::new(),
            resolved: HashMap::new(),
            uniform_values: Vec::new(),
        };
        let root = calls.call(pin, read)?;
        Ok(Self {
            calls: calls.calls,
            root,
            uniform_values: calls.uniform_values,
        })
    }

    /// The shader: each function a part of it, the uniform block holding `consumer_fields` (each
    /// a name and a WGSL type) and the single values, and the entry point `entry` writes, given
    /// the written name of the root function. Returns it with the single values its uniform block
    /// holds, each by its prelude name.
    pub(crate) fn compose(
        self,
        consumer_fields: &[(&str, &str)],
        entry: impl FnOnce(&WrittenNames, &str) -> Result<String>,
    ) -> Result<(ComposedShader, Vec<UniformValue>)> {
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
        let mut prelude = if members.is_empty() {
            String::new()
        } else {
            format!(
                "struct {UNIFORM_STRUCT} {{ {} }}\n@group(0) @binding(0) var<uniform> {UNIFORM_VARIABLE}: {UNIFORM_STRUCT};\n",
                members.join(", ")
            )
        };
        // What converting a value between encodings, or on a function's wire, calls; compacted
        // away when nothing does.
        prelude += &encoding_conversion_wgsl();
        prelude += value_conversion_wgsl();
        let mut composer = WgslComposer::new(&prelude)?;
        // Each one's callees come before it, so their parts are already added.
        let mut parts = Vec::with_capacity(self.calls.len());
        for called in &self.calls {
            parts.push(add_part(&mut composer, called, &parts)?);
        }
        let root = part_of(&parts, self.root)?;
        let composed = composer.finish(|written| entry(written, written.function(root)?))?;
        Ok((composed, self.uniform_values))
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
    let pin_type = output_spec(&graph.nodes, address)?.pin_type;
    if let PinType::ValueFunction(_) = pin_type {
        return Err(unsupported_error!(
            "calling the {pin_type} wired into `{}`, which no ValueFunction computes",
            pin.name
        ));
    }
    Ok(Wired::Value(OutputPin::new_typed(address, pin_type)))
}

/// The ValueFunctions and single values called, resolved as the wiring is walked.
struct Calls<'a> {
    graph: &'a IrGraph,
    calls: Vec<Called<'a>>,
    /// The index in `calls` of each producer, by the type it is read as: a ValueFunction read
    /// along several paths (a diamond) is resolved once.
    resolved: HashMap<(OutputPinAddress, ValueFunctionType), usize>,
    uniform_values: Vec<UniformValue>,
}

impl<'a> Calls<'a> {
    /// What is wired into `pin`, read as `read`: its index in `calls`, those it calls before it.
    fn call(
        &mut self,
        pin: &InputPin<TypedAtConstruction>,
        read: &ValueFunctionType,
    ) -> Result<usize> {
        let key = (pin.require_producer()?.address, read.clone());
        if let Some(&index) = self.resolved.get(&key) {
            return Ok(index);
        }
        let called = match wired_into(self.graph, pin)? {
            Wired::Code(function) => {
                let bound_functions = (function.inputs.iter())
                    .map(|input| {
                        // A function lifted or called by the domain rule is called as it
                        // computes.
                        let read = match input.application {
                            Application::Direct => input.reads.clone(),
                            Application::Lifted | Application::ByDomainRule => {
                                input.wired_type()?
                            }
                        };
                        Ok((input.id.to_string(), self.call(&input.pin, &read)?))
                    })
                    .collect::<Result<_>>()?;
                Called::Code {
                    function,
                    bound_functions,
                    read: read.clone(),
                }
            }
            Wired::Value(producer) => Called::Constant {
                field: self.uniform_field(producer, read.encoding),
                read: read.clone(),
            },
        };
        self.calls.push(called);
        let index = self.calls.len() - 1;
        self.resolved.insert(key, index);
        Ok(index)
    }

    /// The field of the uniform block holding `producer` read in `encoding`: one producer wired
    /// into several inputs is one field.
    fn uniform_field(
        &mut self,
        producer: OutputPin<TypedAtConstruction>,
        encoding: Encoding,
    ) -> String {
        let existing = (self.uniform_values.iter())
            .find(|value| value.producer.address == producer.address && value.encoding == encoding);
        if let Some(value) = existing {
            return value.field.clone();
        }
        let field = format!("value_{}", self.uniform_values.len());
        self.uniform_values.push(UniformValue {
            field: field.clone(),
            producer,
            encoding,
        });
        field
    }
}

/// The part of `called` and its function, `parts` holding the function of each one before it in
/// `FunctionShader::calls`.
fn add_part(
    composer: &mut WgslComposer,
    called: &Called,
    parts: &[PartFunction],
) -> Result<PartFunction> {
    match called {
        Called::Code {
            function,
            bound_functions,
            read,
        } => {
            let bound = (bound_functions.iter())
                .map(|(id, index)| Ok((id.as_str(), part_of(parts, *index)?)))
                .collect::<Result<Vec<_>>>()?;
            let main = add_placed_function(composer, function, &bound)?;
            let computed = function.computed_type();
            // A constant one called as a function ignores its arguments.
            let called = if computed.form != Form::Value || read.form == Form::Value {
                main
            } else {
                let wrapper = ValueFunctionType {
                    encoding: computed.encoding,
                    form: read.form.clone(),
                }
                .wgsl_function_returning("constant", "computed()")?;
                composer
                    .add_part(&wrapper, &[("computed", main)], &NoModules, None)?
                    .function("constant")?
            };
            let (called, encoding) = read_as_value_type(composer, called, computed.encoding, read)?;
            if encoding == read.encoding {
                return Ok(called);
            }
            let converted = conversion_wgsl(
                &encoding,
                &read.encoding,
                &format!("computed({})", read.wgsl_argument_list()?),
            )?;
            composer
                .add_part(
                    &read.wgsl_function_returning("converted", &converted)?,
                    &[("computed", called)],
                    &NoModules,
                    None,
                )?
                .function("converted")
        }
        Called::Constant { field, read } => {
            let constant =
                read.wgsl_function_returning("constant", &format!("{UNIFORM_VARIABLE}.{field}"))?;
            composer
                .add_part(&constant, &[], &NoModules, None)?
                .function("constant")
        }
    }
}

/// The part computing `function` where it is placed, each of its inputs bound to the function
/// `bound` names: its own code alone, or - where a function is lifted into an input or called by
/// the domain rule, or it is passed as a function of its role inputs - wrapped by an entry taking
/// the parameters it computes over. The entry keeps them in private variables of this instance,
/// which each input reads at the point its own UiNode is evaluated at wherever its code calls it -
/// inside a helper, a loop - without rewriting that code (`315-Lifting and the Domain Rule.md`).
fn add_placed_function(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    bound: &[(&str, PartFunction)],
) -> Result<PartFunction> {
    let is_applied = (function.inputs.iter()).any(|input| input.application != Application::Direct);
    if !is_applied && function.role_arguments.is_empty() {
        // Verified here, off the UI thread, by the composition that parses it anyway.
        let part = composer.add_part(
            function.wgsl(),
            bound,
            function.modules(),
            function.dimension(),
        )?;
        return function.verify_signature(composer, &part);
    }
    let bound_to = |name: &str| {
        (bound.iter())
            .find(|(id, _)| *id == name)
            .map(|(_, part)| *part)
            .with_internal_context(|| format!("nothing is bound to `{name}`"))
    };
    let parameters = function.computed_type().parameter_value_types();
    let point = add_point_part(composer, &parameters)?;
    let getters = (0..parameters.len())
        .map(|index| point.function(&format!("point_{index}")))
        .collect::<Result<Vec<_>>>()?;
    // The getter of the `index`-th parameter, read by `input` as `read`.
    let getter = |index: usize, read: &ValueFunctionType, input: &str| {
        let value_type = *parameters
            .get(index)
            .with_internal_context(|| format!("no parameter for `{input}` to read"))?;
        if wgsl_type_of(&read.encoding)? != parameter_wgsl_type(value_type)? {
            return Err(unsupported_error!(
                "reading a parameter, a {}, as `{input}`, a {}",
                value_type.label(),
                read.encoding.value_type().label()
            ));
        }
        Ok(getters[index])
    };

    let mut author_bound = Vec::with_capacity(bound.len() + function.role_arguments.len());
    for input in &function.inputs {
        let name = input.id.as_str();
        let read_by_author = match input.application {
            Application::Direct => bound_to(name)?,
            Application::Lifted => {
                add_lifted_part(composer, input, bound_to(name)?, &parameters, &getters)?
            }
            // It reads the point its UiNode is evaluated at, what is wired then called at what
            // its code computes from it.
            Application::ByDomainRule => getter(0, &input.reads, name)?,
        };
        author_bound.push((name, read_by_author));
    }
    for (index, argument) in function.role_arguments.iter().enumerate() {
        author_bound.push((
            argument.id.as_str(),
            getter(index, &argument.reads, argument.id.as_str())?,
        ));
    }
    let part = composer.add_part(
        function.wgsl(),
        &author_bound,
        function.modules(),
        function.dimension(),
    )?;
    let main = function.verify_signature(composer, &part)?;
    add_entry(composer, function, main, &point, &parameters, bound_to)
}

/// The part reading `input`'s lifted function, bound to `wired`, at the point its UiNode is
/// evaluated at: `getters` read each of the `parameters` it computes over.
fn add_lifted_part(
    composer: &mut WgslComposer,
    input: &ValueFunctionInput,
    wired: PartFunction,
    parameters: &[ValueType],
    getters: &[PartFunction],
) -> Result<PartFunction> {
    let read = input.wired_type()?;
    let indices = parameter_indices(parameters, &read.parameter_value_types())?;
    let names: Vec<String> = (0..indices.len())
        .map(|index| format!("lifted_argument_{index}"))
        .collect();
    let lifted = ValueFunctionType {
        encoding: read.encoding,
        form: Form::Value,
    }
    .wgsl_function_returning(
        "lifted",
        &format!(
            "wired({})",
            (names.iter().map(|name| format!("{name}()")))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )?;
    let mut lifted_bound = vec![("wired", wired)];
    for (name, index) in names.iter().zip(indices) {
        let getter = *getters
            .get(index)
            .with_internal_context(|| format!("no getter of the parameter {index}"))?;
        lifted_bound.push((name.as_str(), getter));
    }
    composer
        .add_part(&lifted, &lifted_bound, &NoModules, None)?
        .function("lifted")
}

/// The entry of `function` placed, `main` computing it once its inputs are bound: it sets the
/// point of `point` from its arguments, the `parameters` it computes over, calls `main` at its
/// own, and calls the function wired into its domain input, bound by `bound_to`, at the result.
fn add_entry(
    composer: &mut WgslComposer,
    function: &HirValueFunction,
    main: PartFunction,
    point: &PartNames,
    parameters: &[ValueType],
    bound_to: impl Fn(&str) -> Result<PartFunction>,
) -> Result<PartFunction> {
    let computed = function.computed_type();
    let own_parameters = function.declared_type().parameter_value_types();
    let own_arguments = (parameter_indices(parameters, &own_parameters)?.into_iter())
        .map(argument_name)
        .collect::<Vec<_>>()
        .join(", ");
    let mut entry_bound = vec![("set_point", point.function("set_point")?), ("main", main)];
    let mut result = format!("main({own_arguments})");
    if let Some(input) = function.domain_input() {
        entry_bound.push(("wired", bound_to(input.id.as_str())?));
        result = format!("wired({result})");
    }
    let entry = computed.wgsl_function(
        "at",
        &format!(
            "set_point({}); return {result};",
            computed.wgsl_argument_list()?
        ),
    )?;
    composer
        .add_part(&entry, &entry_bound, &NoModules, None)?
        .function("at")
}

/// A part keeping a point of `parameters`, a private variable each: `set_point` sets them all,
/// `point_<index>` reads one.
fn add_point_part(composer: &mut WgslComposer, parameters: &[ValueType]) -> Result<PartNames> {
    let mut wgsl = String::new();
    let mut arguments = Vec::with_capacity(parameters.len());
    let mut assignments = String::new();
    for (index, value_type) in parameters.iter().enumerate() {
        let ty = parameter_wgsl_type(*value_type)?;
        wgsl += &format!(
            "var<private> point_value_{index}: {ty};
fn point_{index}() -> {ty} {{ return point_value_{index}; }}
"
        );
        let argument = argument_name(index);
        arguments.push(format!("{argument}: {ty}"));
        assignments += &format!("point_value_{index} = {argument}; ");
    }
    wgsl += &format!("fn set_point({}) {{ {assignments}}}", arguments.join(", "));
    composer.add_part(&wgsl, &[], &NoModules, None)
}

/// The index in `parameters`, those a node computes over, of each of `read`, those of a function
/// it reads: each ValueType's n-th one there, as lifting merges them (`slots::merged_form`).
fn parameter_indices(parameters: &[ValueType], read: &[ValueType]) -> Result<Vec<usize>> {
    let mut seen: HashMap<ValueType, usize> = HashMap::new();
    (read.iter())
        .map(|value_type| {
            let occurrence = seen.entry(*value_type).or_insert(0);
            let index = (parameters.iter().enumerate())
                .filter(|(_, parameter)| *parameter == value_type)
                .nth(*occurrence)
                .map(|(index, _)| index)
                .with_internal_context(|| {
                    format!("the node computes over no {} for it", value_type.label())
                })?;
            *occurrence += 1;
            Ok(index)
        })
        .collect()
}

/// The encoding a shape drawn is computed in: white inside, transparent outside.
const DRAWN_SHAPE_ENCODING: Encoding = Encoding::linear_float_color(AlphaEncoding::Premultiplied);

/// How a ValueFunction's code computing one ValueType is read as another ([`ValueRead::of`]).
enum ValueRead {
    /// Its values as they are, in its own encoding.
    AsComputed(Encoding),
    /// A shape drawn, in [`DRAWN_SHAPE_ENCODING`].
    Drawn,
}

impl ValueRead {
    /// How a ValueFunction computing `computed` is read as a `value_type`: as it is when of that
    /// ValueType - or of a colour ValueType read as another, which its encoding conversion shows
    /// as one - else as the step between the two ValueTypes says (`ValueTypeStep::between`): a
    /// shape drawn. Errs on a step no shader takes by itself: a conversion its wire chooses is a
    /// ValueFunction of its own (`convert_function_with`). Composed here rather than by
    /// `insert_conversions`, which runs once every ValueFunction is spliced
    /// (`308-Called and Inlined Scenes.md`).
    fn of(computed: &Encoding, value_type: ValueType) -> Result<Self> {
        let from = computed.value_type();
        if from == value_type || (from.is_color() && value_type.is_color()) {
            return Ok(ValueRead::AsComputed(*computed));
        }
        match ValueTypeStep::between(&from, &value_type) {
            Some(ValueTypeStep::Drawn) => Ok(ValueRead::Drawn),
            step => Err(unsupported_error!(
                "reading a function computing a {} as one computing a {}, through {step:?}",
                from.label(),
                value_type.label()
            )),
        }
    }

    fn encoding(&self) -> Encoding {
        match self {
            ValueRead::AsComputed(encoding) => *encoding,
            ValueRead::Drawn => DRAWN_SHAPE_ENCODING,
        }
    }
}

/// The encoding a ValueFunction computing `computed` gives once read as a `value_type`
/// ([`ValueRead::of`]), which is then converted to the encoding it is read in.
pub(crate) fn encoding_read_as(computed: &Encoding, value_type: ValueType) -> Result<Encoding> {
    Ok(ValueRead::of(computed, value_type)?.encoding())
}

/// `called`, computing `computed`, read as a value of `read`'s ValueType ([`ValueRead::of`]): the
/// part reading it so - itself, or a shape drawn antialiased over one pixel - and the encoding it
/// gives.
fn read_as_value_type(
    composer: &mut WgslComposer,
    called: PartFunction,
    computed: Encoding,
    read: &ValueFunctionType,
) -> Result<(PartFunction, Encoding)> {
    let encoding = match ValueRead::of(&computed, read.encoding.value_type())? {
        ValueRead::AsComputed(encoding) => return Ok((called, encoding)),
        ValueRead::Drawn => DRAWN_SHAPE_ENCODING,
    };
    let drawn_type = ValueFunctionType {
        encoding,
        form: read.form.clone(),
    };
    // `fwidth`: how far the distance moves over one pixel, the width of its edge.
    // TODO(Compiler) derivatives are undefined where the consumer calls its input in non-uniform
    // control flow (inside an `if` reading the data), and naga does not refuse it: computed once
    // at the entry point, or checked by step 4's "needs the fragment stage" property.
    let coverage = "fn coverage(distance: f32) -> f32 { return clamp(0.5 - distance / max(fwidth(distance), 1e-6), 0.0, 1.0); }";
    let drawn = drawn_type.wgsl_function_returning(
        "drawn",
        &format!("vec4f(coverage(computed({})))", read.wgsl_argument_list()?),
    )?;
    let drawn = composer
        .add_part(
            &format!("{coverage}\n{drawn}"),
            &[("computed", called)],
            &NoModules,
            None,
        )?
        .function("drawn")?;
    Ok((drawn, encoding))
}

/// `expression`, a value of `from`, as one of `to`: in the same WGSL type, a change of width
/// alone is none in a shader.
fn conversion_wgsl(from: &Encoding, to: &Encoding, expression: &str) -> Result<String> {
    match EncodingConversion::between(from, to)? {
        EncodingConversion::Components if wgsl_type_of(from)? == wgsl_type_of(to)? => {
            Ok(expression.to_owned())
        }
        conversion => conversion.wgsl(expression),
    }
}

fn part_of(parts: &[PartFunction], index: usize) -> Result<PartFunction> {
    (parts.get(index).copied())
        .with_internal_context(|| format!("the function {index} calls one added after it"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HirConstant;
    use crate::pin::{InputPinGroup, IntoOutputPin};
    use crate::wgsl_composer::SharedModuleResolver;
    use slots::prelude::NumberValue;
    use slots::{FloatWidth, InputKind, SlotId};

    const NUMBER: Encoding = Encoding::Number(FloatWidth::F32);

    fn single() -> ValueFunctionType {
        ValueFunctionType {
            encoding: NUMBER,
            form: Form::Value,
        }
    }

    fn of_a_position() -> ValueFunctionType {
        ValueFunctionType {
            encoding: NUMBER,
            form: Form::IMAGE,
        }
    }

    /// `a() + b()`, each wired to `wired`.
    fn sum_of_twice(
        graph: &mut IrGraph,
        wired: impl IntoOutputPin,
        input_type: ValueFunctionType,
    ) -> OutputPin<TypedAtConstruction> {
        let wired = wired.into_output_pin();
        let mut sum = HirValueFunction::new(
            "fn main(position: vec2f) -> f32 { return a() + b(); }",
            "main",
            of_a_position(),
            vec![
                (
                    SlotId::new("a").unwrap(),
                    input_type.clone(),
                    InputKind::Ordinary,
                ),
                (SlotId::new("b").unwrap(), input_type, InputKind::Ordinary),
            ],
            SharedModuleResolver::none(),
            None,
        )
        .unwrap();
        sum.input_pin("a").unwrap().connect(wired.clone()).unwrap();
        sum.input_pin("b").unwrap().connect(wired).unwrap();
        graph.add_node(sum)
    }

    fn shader_of(graph: &IrGraph, root: OutputPin<TypedAtConstruction>) -> FunctionShader<'_> {
        let mut pin = InputPin::new_typed("function", root.pin_type());
        pin.connect(root).unwrap();
        FunctionShader::of(graph, &pin, &of_a_position()).unwrap()
    }

    #[test]
    fn a_value_wired_into_two_inputs_is_one_field() {
        let mut graph = IrGraph::new();
        let value = graph.add_node(HirConstant::new(NumberValue(0.5)));
        let sum = sum_of_twice(&mut graph, value, single());
        assert_eq!(shader_of(&graph, sum).uniform_values.len(), 1);
    }

    #[test]
    fn a_function_read_twice_is_resolved_once() {
        let mut graph = IrGraph::new();
        let half = graph.add_node(
            HirValueFunction::new(
                "fn main() -> f32 { return 0.5; }",
                "main",
                single(),
                vec![],
                SharedModuleResolver::none(),
                None,
            )
            .unwrap(),
        );
        let sum = sum_of_twice(&mut graph, half, single());
        let shader = shader_of(&graph, sum);
        assert_eq!(shader.calls.len(), 2);
        let composed = shader.compose(&[], |_, root| {
            Ok(format!(
                "@fragment fn main() -> @location(0) vec4f {{ return vec4f({root}(vec2f())); }}"
            ))
        });
        assert!(composed.is_ok(), "{:?}", composed.err());
    }
}
