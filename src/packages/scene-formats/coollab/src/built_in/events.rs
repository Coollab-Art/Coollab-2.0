//! The built-in scenes of the Events tab: Every, which fires an event at a
//! fixed period, and Flip Flop, which alternates between two events. Each
//! keeps what it needs across steps in a state of its own.

use super::{Audience, BuiltInScene};
use compiler::data_graph::{DataGraph, ErasedDataNode};
use compiler::ir::{DtnConstantDyn, DtnConvertTo, DtnEventWhen, DtnMathExpression, StateSpec};
use compiler::pin::{InputPinGroup, OutputPin};
use runtime::operations::prelude::*;
use slots::prelude::{BoolValue, DurationValue, EventValue, NumberValue, Value};
use slots::{
    Accepts, BoolWidth, ClockRole, EditingSpec, Encoding, InheritedRole, InputSlot,
    InputSlotContract, Interface, OutputSlot, OutputSlotContract, Produces, ResolvedConversion,
    SimpleType, SlotId, TimeEncoding, TimeUnit, TruthThreshold, TypeKind, WireReading,
};
use std::num::NonZeroUsize;
use utils::Result;

pub(super) const EVERY: BuiltInScene = BuiltInScene {
    id: "events.every",
    label: "Every",
    categories: &[],
    keywords: &["metronome", "interval", "timer", "repeat", "tick"],
    interface: every_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    data_node: |_| every(),
};

pub(super) const FLIP_FLOP: BuiltInScene = BuiltInScene {
    id: "events.flip_flop",
    label: "Flip Flop",
    categories: &[],
    keywords: &["toggle", "alternate", "switch"],
    interface: flip_flop_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    data_node: |_| flip_flop(),
};

/// What Every's period starts at.
const DEFAULT_PERIOD_IN_SECONDS: f64 = 1.0;

fn event() -> SimpleType {
    SimpleType::single(TypeKind::Event)
}

fn event_output(id: &str) -> Result<OutputSlot> {
    Ok(OutputSlot::new(OutputSlotContract::new(
        SlotId::new(id)?,
        event(),
        Produces::AtRuntime,
    )))
}

/// Its period in, an event out on each step a new period starts - the first
/// step included - reading the time it inherits.
fn every_interface() -> Result<Interface> {
    let (default, editing_spec) = period_default();
    let period = InputSlot::new(InputSlotContract::new(
        SlotId::new("period")?,
        SimpleType::single(TypeKind::Duration),
        Accepts::only(Encoding::Duration(TimeEncoding::NanosecondsI64)),
    ))
    .with_default(default, editing_spec);
    Ok(Interface {
        inputs: vec![
            period,
            InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::CurrentTime)),
        ],
        outputs: vec![event_output("tick")?],
        functions: Vec::new(),
    })
}

/// Counts the periods the time is into, and fires when the count is not
/// the one the last step kept: on the first step (the state is seeded
/// below any count), at each new period, and on a jump of the time.
fn every() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let time = graph.role_parameter(&InheritedRole::Clock(ClockRole::CurrentTime));
    let (default, editing_spec) = period_default();
    let period = graph.add_parameter_with_default::<DtyDuration>("period", default, editing_spec);
    let time = in_seconds(
        &mut graph,
        WireReading::TimePointToNumber(TimeUnit::Seconds),
        DataType::TIME_POINT,
        time,
    )?;
    let period = in_seconds(
        &mut graph,
        WireReading::DurationToNumber(TimeUnit::Seconds),
        DataType::DURATION,
        period,
    )?;
    // A period of 0 or less fires at the shortest one a step can tell.
    let mut count = DtnMathExpression::new("floor({time} / max({period}, 0.001))");
    count.input_pin("time")?.connect(time)?;
    count.input_pin("period")?.connect(period)?;
    let count = graph.add_node(count);
    let state = StateSpec::<DtyNumber>::new(
        StateId(0),
        NonZeroUsize::MIN,
        constant_graph(Value::Number(NumberValue(-1.0))),
    );
    let previous = state.read(&mut graph, 1);
    state.write(&mut graph, count);
    let mut moved = DtnMathExpression::new("abs({count} - {previous})");
    moved.input_pin("count")?.connect(count)?;
    moved.input_pin("previous")?.connect(previous)?;
    let moved = graph.add_node(moved);
    let tick = event_when(&mut graph, moved)?;
    graph.add_output("tick", tick);
    Ok(Box::new(graph))
}

/// An event in; on every other one it fires A, on the others B, starting
/// with A, and Is A says which it fired last.
fn flip_flop_interface() -> Result<Interface> {
    // Untriggered unless wired, or fired from the Inspector's Trigger button.
    let event = InputSlot::new(InputSlotContract::new(
        SlotId::new("event")?,
        event(),
        Accepts::only(Encoding::Event(BoolWidth::Native)),
    ))
    .with_default(Value::Event(EventValue::default()), EditingSpec::default());
    Ok(Interface {
        inputs: vec![event],
        outputs: vec![
            event_output("a")?,
            event_output("b")?,
            OutputSlot::new(OutputSlotContract::new(
                SlotId::new("is_a")?,
                SimpleType::single(TypeKind::Bool),
                Produces::AtRuntime,
            )),
        ],
        functions: Vec::new(),
    })
}

/// What Every's period starts at, and how it is edited.
fn period_default() -> (Value, EditingSpec) {
    (
        Value::Duration(DurationValue::from_seconds_f64(DEFAULT_PERIOD_IN_SECONDS)),
        EditingSpec::of_soft_range(0.0, 10.0),
    )
}

/// `pin`, of the time type `from`, as a number of seconds.
fn in_seconds<K: PinKind>(
    graph: &mut DataGraph,
    reading: WireReading,
    from: DataType,
    pin: OutputPin<K>,
) -> Result<OutputPin<DtyNumber>> {
    let mut converted = DtnConvertTo::<DtyNumber>::new_from(from);
    converted.conversion = ResolvedConversion::of_reading(reading);
    converted.input.connect(pin)?;
    Ok(graph.add_node(converted))
}

/// Keeps Is A, flipped on each step the event fires: A fires when it turns
/// true, B when it turns false.
fn flip_flop() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let event = graph.add_parameter::<DtyEvent>("event");
    let fired = {
        let mut fired = DtnConvertTo::<DtyInteger>::new_from(DataType::EVENT);
        fired.input.connect(event)?;
        graph.add_node(fired)
    };
    let state = StateSpec::<DtyBool>::new(
        StateId(0),
        NonZeroUsize::MIN,
        constant_graph(Value::Bool(BoolValue(false))),
    );
    let was_a = state.read(&mut graph, 1);
    // Is A, as 0 or 1: flipped when the event fired.
    let mut is_a = DtnMathExpression::new("abs({was_a} - {fired})");
    is_a.input_pin("was_a")?.connect(was_a)?;
    is_a.input_pin("fired")?.connect(fired)?;
    let is_a = graph.add_node(is_a);
    let is_a_bool = truth_of(&mut graph, is_a)?;
    state.write(&mut graph, is_a_bool);
    let fires = |graph: &mut DataGraph, expression: &str| -> Result<_> {
        let mut fires = DtnMathExpression::new(expression);
        fires.input_pin("fired")?.connect(fired)?;
        fires.input_pin("is_a")?.connect(is_a)?;
        let fires = graph.add_node(fires);
        event_when(graph, fires)
    };
    let a = fires(&mut graph, "{fired} * {is_a}")?;
    let b = fires(&mut graph, "{fired} * (1 - {is_a})")?;
    graph.add_output("a", a);
    graph.add_output("b", b);
    graph.add_output("is_a", is_a_bool);
    Ok(Box::new(graph))
}

/// A seed giving `value`.
fn constant_graph(value: Value) -> DataGraph {
    let mut graph = DataGraph::new();
    let constant = graph.add_node(DtnConstantDyn::new(value));
    graph.set_output(constant);
    graph
}

/// Whether `number` is above a half: true for a 1, false for a 0.
fn truth_of(graph: &mut DataGraph, number: OutputPin<DtyNumber>) -> Result<OutputPin<DtyBool>> {
    let mut truth = DtnConvertTo::<DtyBool>::new_from(DataType::NUMBER);
    truth.conversion =
        ResolvedConversion::of_reading(WireReading::NumberToBool(TruthThreshold::DEFAULT));
    truth.input.connect(number)?;
    Ok(graph.add_node(truth))
}

/// An event firing on each step `number` is above a half.
fn event_when(graph: &mut DataGraph, number: OutputPin<DtyNumber>) -> Result<OutputPin<DtyEvent>> {
    let condition = truth_of(graph, number)?;
    let mut when = DtnEventWhen::new();
    when.condition.connect(condition);
    Ok(graph.add_node(when))
}
