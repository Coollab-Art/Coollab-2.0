//! A stiff damped spring, integrated explicitly (forward Euler), placed every
//! frame in substeps at a minimum rate of `min_rate` - an input of the
//! test's root, wired into the call's rate. The integration only stays bounded below a
//! step of 1/100 s: at 240 Hz the spring has nearly settled after a second,
//! the same at 30 and at 60 frames per second, since both cut it into
//! substeps of 1/240 s; at 30 Hz - one substep per frame at 30 frames per
//! second - it has grown instead. The scene's output half shows its position
//! as the last substep left it, read 0 steps back.

use crate::Result;
use compiler::Callee;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::{DataType, DtyFrequency, DtyNumber, FloatTextFormat, StateId};
use slots::prelude::*;
use slots::{
    BoundTypes, ClockRole, EditingSpec, InheritedRole, InputSlot, Interface, LeafType, OutputSlot,
    OutputSlotContract, ProducedEncoding, ReadOut, ResolvedConversion, Route, SlotId, TimeUnit,
    ValueType, ValueTypeStep,
};
use std::num::NonZeroUsize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let min_rate = graph.add_parameter_with_default::<DtyFrequency>(
        "min_rate",
        Value::Frequency(FrequencyValue(240.0)),
        EditingSpec::default(),
    );
    let call = HirCall::new(
        "spring",
        &interface()?,
        &BoundTypes::default(),
        Callee::compiling("a stiff spring", spring()),
        UpdateRate::min_with_default_cap(min_rate),
    )?;
    let position = graph.add_node(call).output_pin()?;
    let mut text = HirFloatToText::new(FloatTextFormat::Decimals(4));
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
            LeafType::single(ValueType::Number),
            ProducedEncoding::AtRuntime,
        ))],
    })
}

/// x'' = -400 x - 4 x', from x = 1 at rest: each step moves the position by
/// the velocity and the velocity by the acceleration, both as they were the
/// step before.
fn spring() -> HirGraph {
    let mut spring = HirGraph::new();
    let frame_delta = {
        let frame_delta = spring.role_parameter(&InheritedRole::Clock(ClockRole::FrameDelta));
        let mut in_seconds = HirConvertTo::<DtyNumber>::new_from(DataType::DURATION);
        let route = ValueTypeStep::between(&ValueType::Duration, &ValueType::Number)
            .and_then(|step| step.route())
            .expect("a duration reads as a number");
        in_seconds.conversion = ResolvedConversion::of_route(Route {
            out: ReadOut::InTimeUnit(TimeUnit::Seconds),
            ..route
        });
        in_seconds
            .input
            .connect(frame_delta)
            .expect("a duration converts to a number");
        spring.add_node(in_seconds)
    };
    let position_state = number_state(StateId(0), 1.0);
    let velocity_state = number_state(StateId(1), 0.0);
    let position = read(&mut spring, &position_state, 1);
    let velocity = read(&mut spring, &velocity_state, 1);
    let mut step = |expression: &str| -> Result<OutputPin<DtyNumber>> {
        let mut expression = HirMathExpression::new(expression);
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
    let shown = read(&mut spring, &position_state, 0);
    spring.set_output(shown);
    spring
}

fn number_state(id: StateId, seed: f64) -> StateSpec<DtyNumber> {
    let mut graph = HirGraph::new();
    let seed = graph.add_node(HirConstant::new(NumberValue(seed)));
    graph.set_output(seed);
    StateSpec::new(id, NonZeroUsize::MIN, graph)
}

/// What `state` was written `steps_ago` steps back.
fn read(
    graph: &mut HirGraph,
    state: &StateSpec<DtyNumber>,
    steps_ago: i64,
) -> OutputPin<DtyNumber> {
    let mut read = HirStateRead::new(state);
    read.steps_ago
        .connect(graph.add_node(HirConstant::new(IntegerValue(steps_ago))));
    graph.add_node(read)
}

fn write(graph: &mut HirGraph, state: &StateSpec<DtyNumber>, next: OutputPin<DtyNumber>) {
    let mut write = HirStateWrite::new(state);
    write.next.connect(next);
    graph.add_node(write);
}
