//! A call across which functions cross: the code of each function wired into it is composed
//! where it is wired and compiled into its callee - one specialization of the callee per code -
//! and the code of each function it returns is composed by the caller, its captures returned
//! as data. See `functions crossing calls` in `compiler/src/lib.rs`.

use super::HirCall;
use crate::compile::expand;
use crate::encodings::{ProducedEncodings, produced_encoding_at};
use crate::gpu_helpers::{
    BakeReader, FunctionCode, FunctionShader, ImageFilter, bake_setting_wired_into,
};
use crate::hir_graph::{ErasedHirNode, HirGraph};
use crate::ir::{HirCapturedFunction, IrGraph, IrNode, output_spec};
use crate::pin::{
    InputPin, OutputPin, OutputPinAddress, OutputPinSpec, OutputPins, PinType, TypedAtConstruction,
};
use crate::{BakeSetting, Callee, CompileDebugOptions};
use runtime::{AuthoredId, UiNodePath};
use slots::{LeafProduction, ProducedEncoding};
use utils::{OptionExt, Result, internal_error, session_hash};

/// A function a specialized callee returns: its code, composed where it computes it, and what
/// feeds each of its captures at its caller.
#[derive(Debug, Clone)]
pub(crate) struct ReturnedFunction {
    /// The index of the output of the call it is: a unit's outputs are its call's, in order, as
    /// its parameters are its arguments.
    output: usize,
    code: FunctionCode,
    captures: Vec<Capture>,
}

/// What feeds a capture of a function a call returns.
#[derive(Debug, Clone)]
enum Capture {
    /// The argument at this index of the call: a function returning what it was passed.
    Argument(usize),
    /// The output of the call named after it (`capture_name`), producing what its producer in the
    /// callee does.
    Output(Vec<LeafProduction>),
}

impl HirCall {
    /// Whether a function crosses it, in or out.
    pub(crate) fn crosses_functions(&self) -> bool {
        let is_function = |pin_type: &PinType| matches!(pin_type, PinType::ValueFunction(_));
        (self.arguments.iter()).any(|pin| is_function(&pin.pin_type()))
            || (self.outputs.iter()).any(|spec| is_function(&spec.pin_type))
    }

    /// It expanded into `graph`, a function crossing it: a call of its callee specialized for the
    /// code of the functions wired into it, then the functions it returns composed here. Its
    /// callee is built already (`build_callees`).
    pub(super) fn expand_crossing(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let built = match self.callee.built() {
            Some(built) => built.map_err(|error| self.at_node(error))?,
            None => {
                return Err(internal_error!(
                    "'{}' is expanded before its callee is built: the HirNode placing it made it while expanding, rather than when it was built",
                    self.label
                ));
            }
        };
        let crossings = self.crossings(graph, built.node.as_ref())?;
        let codes: Vec<Option<(FunctionCode, BakeSetting)>> = (crossings.iter())
            .map(|argument| match argument {
                Crossing::Code {
                    code, bake_setting, ..
                } => Some((code.clone(), *bake_setting)),
                Crossing::Data => None,
            })
            .collect();
        let identity = session_hash(
            &(codes.iter())
                .map(|code| (code.as_ref()).map(|(code, bake_setting)| (code.key(), *bake_setting)))
                .collect::<Vec<_>>(),
        );
        let specialized = self.callee.specialized(
            identity,
            graph.debug_options,
            format!("{} for the functions wired into it", self.callee.name()),
            || specialize(built.node.clone_box(), &codes, graph.debug_options),
        )?;
        let outputs = self.outputs.clone();
        let (call, argument_producers) = self.specialized_call(specialized, crossings)?;
        let returned = call.callee.returned().to_vec();
        let returned_from = ReturnedFrom {
            label: call.label.clone(),
            returned_by: call.call_site.as_ref().map(UiNodePath::outermost),
            bake_setting: call.bake_setting,
        };
        let called = graph.add_atomic(call);
        let mut expanded = Vec::new();
        for (index, spec) in outputs.iter().enumerate() {
            let producer = match &spec.pin_type {
                PinType::ValueFunction(_) => {
                    let function = (returned.iter())
                        .find(|function| function.output == index)
                        .with_internal_context(|| {
                            format!(
                                "the callee of '{}' returns no `{}`",
                                returned_from.label, spec.name
                            )
                        })?;
                    compose_returned(
                        graph,
                        &returned_from,
                        spec,
                        function,
                        &called,
                        &argument_producers,
                    )?
                }
                PinType::Data(_) => called.output_pin_named(&spec.name)?,
            };
            expanded.push((spec.name.clone(), producer));
        }
        Ok(OutputPins::new(expanded))
    }

    /// Each of its arguments as it crosses it into `callee`, its callee's built HirNode: as it is,
    /// or the code of the function wired into it and what feeds that code's captures.
    fn crossings(&self, graph: &mut IrGraph, callee: &dyn ErasedHirNode) -> Result<Vec<Crossing>> {
        let parameters: Vec<PinType> = (callee.input_pins().iter())
            .map(|pin| pin.pin_type())
            .collect();
        if parameters.len() < self.arguments.len() {
            return Err(internal_error!(
                "'{}' passes {} arguments to a callee of {} parameters",
                self.label,
                self.arguments.len(),
                parameters.len()
            ));
        }
        (self.arguments.iter().zip(&parameters))
            .map(|(argument, parameter)| match parameter {
                PinType::ValueFunction(read) => {
                    let bake_setting =
                        bake_setting_wired_into(graph, argument)?.unwrap_or_default();
                    let (code, captures) = FunctionShader::of(
                        graph,
                        argument,
                        read,
                        ImageFilter::Hardware,
                        &BakeReader::without_grid(),
                    )
                    .and_then(FunctionShader::into_code)
                    .map_err(|error| {
                        error.context(format!(
                            "composing the function wired into `{}` of '{}'",
                            argument.name, self.label
                        ))
                    })?;
                    Ok(Crossing::Code {
                        code,
                        captures,
                        bake_setting,
                    })
                }
                PinType::Data(_) => {
                    if let PinType::ValueFunction(_) = argument.pin_type() {
                        return Err(internal_error!(
                            "'{}' passes a function as `{}`, which its callee takes as data",
                            self.label,
                            argument.name
                        ));
                    }
                    Ok(Crossing::Data)
                }
            })
            .collect()
    }

    /// Its call of `specialized`, its arguments `crossings`: its data arguments, then each code's
    /// captures in its place; its data outputs, then the captures of what it returns. And what
    /// feeds each of its arguments, by index.
    fn specialized_call(
        self,
        specialized: Callee,
        crossings: Vec<Crossing>,
    ) -> Result<(HirCall, Vec<Option<OutputPin<TypedAtConstruction>>>)> {
        let mut arguments = Vec::new();
        for (argument, crossing) in self.arguments.into_iter().zip(crossings) {
            match crossing {
                Crossing::Data => arguments.push(argument),
                Crossing::Code { code, captures, .. } => {
                    let accepts = code.capture_accepts();
                    for (index, producer) in captures.into_iter().enumerate() {
                        let mut pin = InputPin::new_typed(
                            capture_name(&argument.name, index),
                            producer.pin_type(),
                        );
                        if let Some(accepts) = accepts.get(index) {
                            pin = pin.with_part_accepts(accepts.clone());
                        }
                        pin.connect(producer)?;
                        arguments.push(pin);
                    }
                }
            }
        }
        let argument_producers = (arguments.iter())
            .map(|pin| pin.require_producer().ok())
            .collect();
        let (mut outputs, mut output_roles) = (Vec::new(), Vec::new());
        for (spec, role) in self.outputs.iter().zip(&self.output_roles) {
            if !matches!(spec.pin_type, PinType::ValueFunction(_)) {
                outputs.push(spec.clone());
                output_roles.push(role.clone());
            }
        }
        for function in specialized.returned() {
            let returned_as = (self.outputs.get(function.output)).with_internal_context(|| {
                format!("'{}' has no output {}", self.label, function.output)
            })?;
            for (index, pin_type) in function.code.capture_types().iter().enumerate() {
                if let Some(Capture::Output(produces)) = function.captures.get(index) {
                    outputs.push(
                        OutputPinSpec::new(
                            capture_name(&returned_as.name, index),
                            pin_type.clone(),
                        )
                        .with_produces(produces.clone()),
                    );
                    output_roles.push(None);
                }
            }
        }
        let call = HirCall {
            label: self.label,
            call_site: self.call_site,
            bake_setting: self.bake_setting,
            callee: specialized,
            arguments,
            outputs,
            output_roles,
            shared_encodings: self.shared_encodings,
            update_rate: self.update_rate,
        };
        Ok((call, argument_producers))
    }
}

/// The call a function is returned from.
struct ReturnedFrom {
    label: String,
    /// The UiNode placing the call, if any.
    returned_by: Option<AuthoredId>,
    /// That UiNode's switch.
    bake_setting: BakeSetting,
}

/// The function `function` the output `spec` of the call `returned_from` returns, composed here:
/// its code, its captures fed by the arguments `argument_producers` or the outputs of `called`,
/// the call.
fn compose_returned(
    graph: &mut IrGraph,
    returned_from: &ReturnedFrom,
    spec: &OutputPinSpec,
    function: &ReturnedFunction,
    called: &OutputPins,
    argument_producers: &[Option<OutputPin<TypedAtConstruction>>],
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut captured = HirCapturedFunction::new(function.code.clone());
    captured.label = Some(format!("{}.{}", returned_from.label, spec.name));
    captured.returned_by = returned_from.returned_by;
    captured.bake_setting = returned_from.bake_setting;
    let producers = (function.captures.iter().enumerate())
        .map(|(index, capture)| match capture {
            Capture::Argument(argument) => (argument_producers.get(*argument))
                .cloned()
                .flatten()
                .with_internal_context(|| {
                    format!("no argument {argument} feeds a returned capture")
                }),
            Capture::Output(_) => called.output_pin_named(&capture_name(&spec.name, index)),
        })
        .collect::<Result<Vec<_>>>()?;
    captured.connect_captures(producers)?;
    Ok(graph.add_atomic(captured))
}

/// An argument of a call, as it crosses it.
enum Crossing {
    Data,
    Code {
        code: FunctionCode,
        captures: Vec<OutputPin<TypedAtConstruction>>,
        /// The switch of the UiNode it comes from, which a composition reading it in the callee
        /// obeys.
        bake_setting: BakeSetting,
    },
}

/// The name of the capture at `index` of the function crossing as `slot`: a slot id holds no
/// `.`, so it collides with no slot's.
fn capture_name(slot: &str, index: usize) -> String {
    format!("{slot}.capture_{index}")
}

/// The specialization of the callee whose built HirNode is `node` for the code `codes` gives each
/// of its function parameters, by index: the unit it is, each such parameter fed that code - whose
/// captures become parameters of the unit in its place - expanded; and each function it returns,
/// its code composed from the expanded graph, its captures outputs of the unit in its place - but
/// a capture it was passed, which its caller feeds from that argument. Its outputs are matched to
/// its call's by index, whatever its graph names them.
fn specialize(
    mut node: Box<dyn ErasedHirNode>,
    codes: &[Option<(FunctionCode, BakeSetting)>],
    options: CompileDebugOptions,
) -> Result<(IrGraph, Vec<ReturnedFunction>)> {
    let mut unit = HirGraph::new();
    for (index, pin) in node.input_pins_mut().into_iter().enumerate() {
        if pin.from().is_some() || pin.is_inherited() {
            continue;
        }
        match codes.get(index).cloned().flatten() {
            None => unit.forward_input(pin)?,
            Some((code, bake_setting)) => {
                let captures: Vec<_> = (code.capture_types().iter().enumerate())
                    .map(|(capture, pin_type)| {
                        unit.add_parameter_dyn(capture_name(pin.name(), capture), pin_type.clone())
                    })
                    .collect();
                let mut captured = HirCapturedFunction::new(code);
                captured.label = Some(pin.name().to_owned());
                captured.bake_setting = bake_setting;
                captured.connect_captures(captures)?;
                let captured = unit.add_node(captured);
                pin.connect_dyn(captured)?;
            }
        }
    }
    let outputs = unit.add_erased_node(node);
    for (name, output) in outputs.iter() {
        unit.add_output(name, output.clone());
    }
    let mut graph = expand(Box::new(unit), options)?;
    let mut known = ProducedEncodings::default();
    let mut returned = Vec::new();
    let mut capture_outputs = Vec::new();
    let mut data_outputs = Vec::new();
    for (output_index, output) in std::mem::take(&mut graph.outputs).into_iter().enumerate() {
        let PinType::ValueFunction(read) = &output.pin_type else {
            data_outputs.push(output);
            continue;
        };
        let mut reading = InputPin::new_typed(output.name.clone(), output.pin_type.clone());
        reading.connect(OutputPin::new_typed(output.from, output.pin_type.clone()))?;
        let (code, producers) = FunctionShader::of(
            &mut graph,
            &reading,
            read,
            ImageFilter::Hardware,
            &BakeReader::without_grid(),
        )?
        .into_code()?;
        let captures = (producers.into_iter().enumerate())
            .map(|(index, producer)| {
                let node = (graph.nodes.get(producer.address.node.0))
                    .with_internal_context(|| format!("no IrNode {}", producer.address.node.0))?;
                Ok(match node {
                    IrNode::Parameter(parameter) => Capture::Argument(parameter.index),
                    _ => {
                        let produces = produced_in_callee(&graph, &mut known, producer.address)?;
                        capture_outputs.push((capture_name(&output.name, index), producer));
                        Capture::Output(produces)
                    }
                })
            })
            .collect::<Result<_>>()?;
        returned.push(ReturnedFunction {
            output: output_index,
            code,
            captures,
        });
    }
    graph.outputs = data_outputs;
    for (name, producer) in capture_outputs {
        graph.add_output(name, producer);
    }
    Ok((graph, returned))
}

/// What `from`, an output of `graph`, produces, as an output of the call to `graph` produces it: an
/// encoding its producer says comes from one of its own inputs (`ProducedEncoding::SameAs`) is
/// resolved in `graph`, where those inputs are - unknown there, it is known only at runtime.
fn produced_in_callee(
    graph: &IrGraph,
    known: &mut ProducedEncodings,
    from: OutputPinAddress,
) -> Result<Vec<LeafProduction>> {
    (output_spec(&graph.nodes, from)?.produces.into_iter())
        .map(|(path, produces)| {
            let produces = match produces {
                ProducedEncoding::Fixed(_) | ProducedEncoding::AtRuntime => produces,
                ProducedEncoding::SameAs(_)
                | ProducedEncoding::NamedBy(_)
                | ProducedEncoding::Join(_) => produced_encoding_at(graph, known, from, &path)?
                    .map_or(ProducedEncoding::AtRuntime, ProducedEncoding::Fixed),
            };
            Ok((path, produces))
        })
        .collect()
}
