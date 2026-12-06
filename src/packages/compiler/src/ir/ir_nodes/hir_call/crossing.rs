//! A call across which functions cross: the code of each function wired into it is composed
//! where it is wired and compiled into its callee - one specialization of the callee per code -
//! and the code of each function it returns is composed by the caller, its captures returned
//! as data. See `functions crossing calls` in `compiler/src/lib.rs`.

use super::HirCall;
use crate::Callee;
use crate::compile::expand;
use crate::gpu_helpers::{FunctionCode, FunctionShader, ImageFilter};
use crate::hir_graph::{ErasedHirNode, HirGraph};
use crate::ir::{HirCapturedFunction, IrGraph, IrNode, output_spec};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, OutputPins, PinType, TypedAtConstruction};
use slots::LeafProduction;
use utils::{OptionExt, Result, internal_error, session_hash};

/// A function a specialized callee returns: its code, composed where it computes it, and what
/// feeds each of its captures at its caller.
#[derive(Debug, Clone)]
pub(crate) struct ReturnedFunction {
    /// The output of the call it is.
    output: String,
    code: FunctionCode,
    captures: Vec<Capture>,
}

/// What feeds a capture of a function a call returns.
#[derive(Debug, Clone)]
enum Capture {
    /// The argument at this index of the call: a function returning what it was passed.
    Argument(usize),
    /// The output of the call it is named after (`capture_name`), producing what its producer in
    /// the callee does.
    Output(Vec<LeafProduction>),
}

/// Attached to the error of an expansion meeting a call whose callee must be built first, which
/// [`expand_building_callees`](crate::compile) builds before expanding again.
#[derive(Debug, Clone)]
pub(crate) struct BuildFirst(pub(crate) Callee);

impl HirCall {
    /// Whether a function crosses it, in or out.
    pub(crate) fn crosses_functions(&self) -> bool {
        let is_function = |pin_type: &PinType| matches!(pin_type, PinType::ValueFunction(_));
        (self.arguments.iter()).any(|pin| is_function(&pin.pin_type()))
            || (self.outputs.iter()).any(|spec| is_function(&spec.pin_type))
    }

    /// It expanded into `graph`, a function crossing it: a call of its callee specialized for the
    /// code of the functions wired into it, then the functions it returns composed here. Errs with
    /// [`BuildFirst`] until its callee is built.
    pub(super) fn expand_crossing(self, graph: &mut IrGraph) -> Result<OutputPins> {
        let built = match self.callee.built() {
            Some(built) => built.map_err(|error| self.at_node(error))?,
            None => {
                return Err(internal_error!(
                    "'{}' is expanded before its callee is built",
                    self.label
                )
                .attach(BuildFirst(self.callee.clone())));
            }
        };
        let parameters: Vec<PinType> = (built.node.input_pins().iter())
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
        // Each argument as it crosses: as it is, or the code of the function wired into it and
        // what feeds that code's captures.
        let mut crossing: Vec<Crossing> = Vec::with_capacity(self.arguments.len());
        for (argument, parameter) in self.arguments.iter().zip(&parameters) {
            crossing.push(match parameter {
                PinType::ValueFunction(read) => {
                    let (code, captures) =
                        FunctionShader::of(graph, argument, read, ImageFilter::Hardware)
                            .and_then(FunctionShader::into_code)
                            .map_err(|error| {
                                error.context(format!(
                                    "composing the function wired into `{}` of '{}'",
                                    argument.name, self.label
                                ))
                            })?;
                    Crossing::Code { code, captures }
                }
                PinType::Data(_) => {
                    if let PinType::ValueFunction(_) = argument.pin_type() {
                        return Err(internal_error!(
                            "'{}' passes a function as `{}`, which its callee takes as data",
                            self.label,
                            argument.name
                        ));
                    }
                    Crossing::Data
                }
            });
        }
        let identity = session_hash(
            &(crossing.iter())
                .map(|argument| match argument {
                    Crossing::Code { code, .. } => Some(code.key()),
                    Crossing::Data => None,
                })
                .collect::<Vec<_>>(),
        );
        let codes: Vec<Option<FunctionCode>> = (crossing.iter())
            .map(|argument| match argument {
                Crossing::Code { code, .. } => Some(code.clone()),
                Crossing::Data => None,
            })
            .collect();
        let specialized = self.callee.specialized(
            identity,
            format!("{} for the functions wired into it", self.callee.name()),
            || specialize(built.node.clone_box(), &codes),
        )?;
        // The call of the specialization: its data arguments, then each code's captures in its
        // place; its data outputs, then the captures of what it returns.
        let mut arguments = Vec::new();
        for (argument, crossing) in self.arguments.into_iter().zip(crossing) {
            match crossing {
                Crossing::Data => arguments.push(argument),
                Crossing::Code { code, captures } => {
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
        let argument_producers: Vec<Option<OutputPin<TypedAtConstruction>>> = (arguments.iter())
            .map(|pin| pin.require_producer().ok())
            .collect();
        let returned = specialized.returned().to_vec();
        let (mut outputs, mut output_roles) = (Vec::new(), Vec::new());
        for (spec, role) in self.outputs.iter().zip(&self.output_roles) {
            if !matches!(spec.pin_type, PinType::ValueFunction(_)) {
                outputs.push(spec.clone());
                output_roles.push(role.clone());
            }
        }
        for function in &returned {
            for (index, pin_type) in function.code.capture_types().iter().enumerate() {
                if let Some(Capture::Output(produces)) = function.captures.get(index) {
                    outputs.push(
                        OutputPinSpec::new(capture_name(&function.output, index), pin_type.clone())
                            .with_produces(produces.clone()),
                    );
                    output_roles.push(None);
                }
            }
        }
        let call = HirCall {
            label: self.label.clone(),
            call_site: self.call_site,
            callee: specialized,
            arguments,
            outputs,
            output_roles,
            shared_encodings: self.shared_encodings,
            update_rate: self.update_rate,
        };
        let called = graph.add_atomic(call);
        let mut expanded = Vec::new();
        for spec in &self.outputs {
            let producer = match &spec.pin_type {
                PinType::ValueFunction(_) => {
                    let function = (returned.iter())
                        .find(|function| function.output == spec.name)
                        .with_internal_context(|| {
                            format!("the callee of '{}' returns no `{}`", self.label, spec.name)
                        })?;
                    let mut captured = HirCapturedFunction::new(function.code.clone());
                    captured.label = Some(format!("{}.{}", self.label, spec.name));
                    let producers = (function.captures.iter().enumerate())
                        .map(|(index, capture)| match capture {
                            Capture::Argument(argument) => (argument_producers.get(*argument))
                                .cloned()
                                .flatten()
                                .with_internal_context(|| {
                                    format!("no argument {argument} feeds a returned capture")
                                }),
                            Capture::Output(_) => {
                                called.output_pin_named(&capture_name(&function.output, index))
                            }
                        })
                        .collect::<Result<Vec<_>>>()?;
                    captured.connect_captures(producers)?;
                    graph.add_atomic(captured)
                }
                PinType::Data(_) => called.output_pin_named(&spec.name)?,
            };
            expanded.push((spec.name.clone(), producer));
        }
        Ok(OutputPins::new(expanded))
    }
}

/// An argument of a call, as it crosses it.
enum Crossing {
    Data,
    Code {
        code: FunctionCode,
        captures: Vec<OutputPin<TypedAtConstruction>>,
    },
}

/// The name of the capture at `index` of the function crossing as `slot`: a slot id holds no
/// `.`, so it collides with no slot's.
fn capture_name(slot: &str, index: usize) -> String {
    format!("{slot}.capture_{index}")
}

/// The unit `node` is, each of its function parameters given the code of `codes` at its index -
/// its captures parameters of the unit in its place - expanded, and the functions it returns
/// composed: each read from its outputs, its captures output in its place but those it was passed.
fn specialize(
    mut node: Box<dyn ErasedHirNode>,
    codes: &[Option<FunctionCode>],
) -> Result<(IrGraph, Vec<ReturnedFunction>)> {
    let mut unit = HirGraph::new();
    for (index, pin) in node.input_pins_mut().into_iter().enumerate() {
        if pin.from().is_some() || pin.is_inherited() {
            continue;
        }
        match codes.get(index).cloned().flatten() {
            None => unit.forward_input(pin)?,
            Some(code) => {
                let captures: Vec<_> = (code.capture_types().iter().enumerate())
                    .map(|(capture, pin_type)| {
                        unit.add_parameter_dyn(capture_name(pin.name(), capture), pin_type.clone())
                    })
                    .collect();
                let mut captured = HirCapturedFunction::new(code);
                captured.label = Some(pin.name().to_owned());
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
    let mut graph = expand(Box::new(unit))?;
    let mut returned = Vec::new();
    let mut capture_outputs = Vec::new();
    let mut data_outputs = Vec::new();
    for output in std::mem::take(&mut graph.outputs) {
        let PinType::ValueFunction(read) = &output.pin_type else {
            data_outputs.push(output);
            continue;
        };
        let mut reading = InputPin::new_typed(output.name.clone(), output.pin_type.clone());
        reading.connect(OutputPin::new_typed(output.from, output.pin_type.clone()))?;
        let (code, producers) =
            FunctionShader::of(&graph, &reading, read, ImageFilter::Hardware)?.into_code()?;
        let captures = (producers.into_iter().enumerate())
            .map(|(index, producer)| {
                let node = (graph.nodes.get(producer.address.node.0))
                    .with_internal_context(|| format!("no IrNode {}", producer.address.node.0))?;
                Ok(match node {
                    IrNode::Parameter(parameter) => Capture::Argument(parameter.index),
                    _ => {
                        let produces = output_spec(&graph.nodes, producer.address)?.produces;
                        capture_outputs.push((capture_name(&output.name, index), producer));
                        Capture::Output(produces)
                    }
                })
            })
            .collect::<Result<_>>()?;
        returned.push(ReturnedFunction {
            output: output.name,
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
