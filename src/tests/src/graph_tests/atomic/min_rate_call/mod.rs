//! A stiff damped spring, integrated explicitly (forward Euler), placed every
//! frame in substeps of at least `min_rate` - an input of the test's root,
//! wired into the call's rate. The integration only stays bounded below a
//! step of 1/100 s: at 240 Hz the spring has nearly settled after a second,
//! the same at 30 and at 60 frames per second, since both cut it into
//! substeps of 1/240 s; at 30 Hz - one substep per frame at 30 frames per
//! second - it has grown instead. The scene shows its position one substep
//! back: a state is read in the past.

use crate::Result;
use compiler::Callee;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::{DataType, DtyFrequency, DtyNumber, FloatTextFormat, StateId};
use slots::prelude::*;
use slots::{
    BoundConversion, BoundTypes, ClockRole, EditingSpec, InheritedRole, InputSlot, Interface,
    OutputSlot, OutputSlotContract, Produces, SimpleType, SlotId, TimeUnit, TypeKind, WireReading,
};
use std::num::NonZeroUsize;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let min_rate = graph.add_parameter_with_default::<DtyFrequency>(
        "min_rate",
        Value::Frequency(FrequencyValue(240.0)),
        EditingSpec::default(),
    );
    let mut call = DtnCall::new(
        "spring",
        &interface()?,
        &BoundTypes::default(),
        Callee::compiling("a stiff spring", spring()),
        UpdateRate::AtLeast,
    )?;
    call.rate_pin()?.connect(min_rate);
    let position = graph.add_node(call).output_pin()?;
    let mut text = DtnFloatToText::new(FloatTextFormat::Decimals(4));
    text.float.connect(position)?;
    let text = graph.add_node(text);
    graph.set_output(text);
    Ok(Box::new(graph))
}

/// What the spring takes: the frame delta of its clock.
fn interface() -> Result<Interface> {
    Ok(Interface {
        inputs: vec![InputSlot::of_inherited_role(InheritedRole::Clock(
            ClockRole::FrameDelta,
        ))],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("position")?,
            SimpleType::single(TypeKind::Number),
            Produces::AtRuntime,
        ))],
        functions: Vec::new(),
    })
}

/// x'' = -400 x - 4 x', from x = 1 at rest: each step moves the position by
/// the velocity and the velocity by the acceleration, both as they were the
/// step before.
fn spring() -> DataGraph {
    let mut spring = DataGraph::new();
    let frame_delta = {
        let frame_delta = spring.role_parameter(&InheritedRole::Clock(ClockRole::FrameDelta));
        let mut in_seconds = DtnConvertTo::<DtyNumber>::new_from(DataType::DURATION);
        in_seconds.conversion =
            BoundConversion::of_reading(WireReading::DurationToNumber(TimeUnit::Seconds));
        in_seconds
            .input
            .connect(frame_delta)
            .expect("a duration converts to a number");
        spring.add_node(in_seconds)
    };
    let position_state = number_state(StateId(0), 1.0);
    let velocity_state = number_state(StateId(1), 0.0);
    let position = last_step(&mut spring, &position_state);
    let velocity = last_step(&mut spring, &velocity_state);
    let mut step = |expression: &str| -> Result<OutputPin<DtyNumber>> {
        let mut expression = DtnMathExpression::new(expression);
        expression.input_pin("x")?.connect(position)?;
        expression.input_pin("v")?.connect(velocity)?;
        expression.input_pin("dt")?.connect(frame_delta)?;
        Ok(spring.add_node(expression))
    };
    let next_position = step("{x} + {v} * {dt}").expect("the expression is valid");
    let next_velocity =
        step("{v} - (400 * {x} + 4 * {v}) * {dt}").expect("the expression is valid");
    write(&mut spring, &position_state, next_position);
    write(&mut spring, &velocity_state, next_velocity);
    spring.set_output(position);
    spring
}

fn number_state(id: StateId, initial: f64) -> StateSpec<DtyNumber> {
    let mut graph = DataGraph::new();
    let initial = graph.add_node(DtnConstant::new(NumberValue(initial)));
    graph.set_output(initial);
    StateSpec::new(id, NonZeroUsize::MIN, graph)
}

/// What `state` was written in the step before.
fn last_step(graph: &mut DataGraph, state: &StateSpec<DtyNumber>) -> OutputPin<DtyNumber> {
    let mut read = DtnStateRead::new(state);
    read.steps_ago
        .connect(graph.add_node(DtnConstant::new(IntegerValue(1))));
    graph.add_node(read)
}

fn write(graph: &mut DataGraph, state: &StateSpec<DtyNumber>, next: OutputPin<DtyNumber>) {
    let mut write = DtnStateWrite::new(state);
    write.next.connect(next);
    graph.add_node(write);
}
