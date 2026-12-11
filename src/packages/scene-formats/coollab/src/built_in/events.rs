//! The built-in scenes of the Events tab: Every, which fires an event at a
//! fixed period, Flip Flop, which alternates between two events, and On
//! First Frame, which fires once, the default of a spawner's event. Each
//! keeps what it needs across steps in a state of its own. See
//! `303-Every and Flip Flop.md`.

use super::{Audience, BuiltInScene};
use compiler::hir_graph::{ErasedHirNode, HirGraph};
use compiler::ir::{HirConstant, HirConvertTo, HirEventWhen, HirMathExpression, StateSpec};
use compiler::pin::{InputPinGroup, OutputPin, PinKind};
use runtime::operations::prelude::*;
use slots::prelude::{BoolValue, DurationValue, EventValue, NumberValue, Value};
use slots::{
    AcceptedEncodings, ClockRole, EditingSpec, Encoding, InheritedRole, InputSlot,
    InputSlotContract, Interface, LeafType, OutputSlot, OutputSlotContract, ProducedEncoding,
    SlotId, TimeEncodingUnit, ValueType,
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
    hir_node: |_| every(),
};

pub(super) const FLIP_FLOP: BuiltInScene = BuiltInScene {
    id: "events.flip_flop",
    label: "Flip Flop",
    categories: &[],
    keywords: &["toggle", "alternate", "switch"],
    interface: flip_flop_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| flip_flop(),
};

pub(super) const ON_FIRST_FRAME: BuiltInScene = BuiltInScene {
    id: "events.on_first_frame",
    label: "On First Frame",
    categories: &[],
    keywords: &["start", "begin", "once", "initial", "startup", "restart"],
    interface: on_first_frame_interface,
    quick_fixes: &[],
    audience: Audience::Users,
    hir_node: |_| on_first_frame(),
};

const DEFAULT_PERIOD_IN_SECONDS: f64 = 1.0;

/// Its period in, an event out on each step a new period starts - the first
/// step included - reading the time it inherits.
fn every_interface() -> Result<Interface> {
    let (default, editing_spec) = period_default_and_editing_spec();
    let period = InputSlot::new(InputSlotContract::new(
        SlotId::new("period")?,
        LeafType::single(ValueType::Duration),
        AcceptedEncodings::only(Encoding::Duration {
            unit: TimeEncodingUnit::Nanoseconds,
        }),
    ))
    .with_default(default, editing_spec);
    Ok(Interface {
        inputs: vec![
            period,
            InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::CurrentTime)),
        ],
        outputs: vec![event_output("tick")?],
    })
}

/// Counts the periods the time is into, and fires when the count is not
/// the one the last step kept: on the first step (the state is seeded
/// below any count), at each new period, and on a jump of the time.
fn every() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let time = graph.role_parameter(&InheritedRole::Clock(ClockRole::CurrentTime));
    let time = in_seconds(&mut graph, DataType::TIME_POINT, time)?;
    let period = {
        let (default, editing_spec) = period_default_and_editing_spec();
        let period =
            graph.add_parameter_with_default::<DtyDuration>("period", default, editing_spec);
        in_seconds(&mut graph, DataType::DURATION, period)?
    };
    let count = {
        // A period of 0 or less fires at the shortest one a step can tell.
        let mut count = HirMathExpression::new("floor({time} / max({period}, 0.001))");
        count.input_pin("time")?.connect(time)?;
        count.input_pin("period")?.connect(period)?;
        graph.add_node(count)
    };
    let state = StateSpec::<DtyNumber>::new(
        StateId::named("period count"),
        NonZeroUsize::MIN,
        HirGraph::of_constant(Value::Number(NumberValue(-1.0))),
    );
    let previous = state.read(&mut graph, 1);
    state.write(&mut graph, count);
    let count_change = {
        let mut count_change = HirMathExpression::new("abs({count} - {previous})");
        count_change.input_pin("count")?.connect(count)?;
        count_change.input_pin("previous")?.connect(previous)?;
        graph.add_node(count_change)
    };
    let changed = truth_of(&mut graph, count_change)?;
    let tick = event_when(&mut graph, changed);
    graph.add_output("tick", tick);
    Ok(Box::new(graph))
}

/// Nothing in, an event out on the first step it runs.
fn on_first_frame_interface() -> Result<Interface> {
    Ok(Interface {
        inputs: Vec::new(),
        outputs: vec![event_output("event")?],
    })
}

/// Fires on the first step it runs, then never again: a state seeded at 1,
/// written 0. So it fires again where its state starts over - placed anew,
/// or after a restart - but not across a recompile, which keeps its state.
fn on_first_frame() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let state = StateSpec::<DtyNumber>::new(
        StateId::named("is first frame"),
        NonZeroUsize::MIN,
        HirGraph::of_constant(Value::Number(NumberValue(1.0))),
    );
    let is_first = state.read(&mut graph, 1);
    let never_again = graph.add_node(HirConstant::new(NumberValue(0.0)));
    state.write(&mut graph, never_again);
    let is_first = truth_of(&mut graph, is_first)?;
    let event = event_when(&mut graph, is_first);
    graph.add_output("event", event);
    Ok(Box::new(graph))
}

/// An event in; on every other one it fires A, on the others B, starting
/// with A, and Is A says which it fired last.
fn flip_flop_interface() -> Result<Interface> {
    // Untriggered unless wired, or fired from the Inspector's Trigger button.
    let event = InputSlot::new(InputSlotContract::new(
        SlotId::new("event")?,
        event_type(),
        AcceptedEncodings::only(Encoding::Event),
    ))
    .with_default(Value::Event(EventValue::default()), EditingSpec::default());
    Ok(Interface {
        inputs: vec![event],
        outputs: vec![
            event_output("a")?,
            event_output("b")?,
            OutputSlot::new(OutputSlotContract::new(
                SlotId::new("is_a")?,
                LeafType::single(ValueType::Bool),
                ProducedEncoding::AtRuntime,
            )),
        ],
    })
}

/// Keeps Is A, flipped on each step the event fires: A fires when it turns
/// true, B when it turns false. Its logic is arithmetic on 0 and 1.
fn flip_flop() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let event = graph.add_parameter::<DtyEvent>("event");
    let fired = {
        let mut fired = HirConvertTo::<DtyInteger>::new_from(DataType::EVENT);
        fired.input.connect(event)?;
        graph.add_node(fired)
    };
    let state = StateSpec::<DtyBool>::new(
        StateId::named("is a"),
        NonZeroUsize::MIN,
        HirGraph::of_constant(Value::Bool(BoolValue(false))),
    );
    let was_a = state.read(&mut graph, 1);
    // Flipped when the event fired.
    let is_a_number = {
        let mut is_a_number = HirMathExpression::new("abs({was_a} - {fired})");
        is_a_number.input_pin("was_a")?.connect(was_a)?;
        is_a_number.input_pin("fired")?.connect(fired)?;
        graph.add_node(is_a_number)
    };
    let is_a = truth_of(&mut graph, is_a_number)?;
    state.write(&mut graph, is_a);
    let event_where = |graph: &mut HirGraph, expression: &str| -> Result<_> {
        let condition = {
            let mut condition = HirMathExpression::new(expression);
            condition.input_pin("fired")?.connect(fired)?;
            condition.input_pin("is_a")?.connect(is_a_number)?;
            graph.add_node(condition)
        };
        let condition = truth_of(graph, condition)?;
        Ok(event_when(graph, condition))
    };
    let a = event_where(&mut graph, "{fired} * {is_a}")?;
    let b = event_where(&mut graph, "{fired} * (1 - {is_a})")?;
    graph.add_output("a", a);
    graph.add_output("b", b);
    graph.add_output("is_a", is_a);
    Ok(Box::new(graph))
}

fn event_type() -> LeafType {
    LeafType::single(ValueType::Event)
}

fn event_output(id: &str) -> Result<OutputSlot> {
    Ok(OutputSlot::new(OutputSlotContract::new(
        SlotId::new(id)?,
        event_type(),
        ProducedEncoding::AtRuntime,
    )))
}

/// What Every's period starts at, and how it is edited.
fn period_default_and_editing_spec() -> (Value, EditingSpec) {
    (
        Value::Duration(DurationValue::from_seconds_f64(DEFAULT_PERIOD_IN_SECONDS)),
        EditingSpec::of_soft_range(0.0, 10.0),
    )
}

/// `time`, of the time type `from`, as a number of seconds.
fn in_seconds<K: PinKind>(
    graph: &mut HirGraph,
    from: DataType,
    time: OutputPin<K>,
) -> Result<OutputPin<DtyNumber>> {
    let mut seconds = HirConvertTo::<DtyNumber>::as_a_wire_reads(from)?;
    seconds.input.connect(time)?;
    Ok(graph.add_node(seconds))
}

/// Whether `number` is above a half: true for a 1, false for a 0.
fn truth_of(graph: &mut HirGraph, number: OutputPin<DtyNumber>) -> Result<OutputPin<DtyBool>> {
    let mut truth = HirConvertTo::<DtyBool>::as_a_wire_reads(DataType::NUMBER)?;
    truth.input.connect(number)?;
    Ok(graph.add_node(truth))
}

/// An event firing on each step `condition` holds.
fn event_when(graph: &mut HirGraph, condition: OutputPin<DtyBool>) -> OutputPin<DtyEvent> {
    let mut when = HirEventWhen::new();
    when.condition.connect(condition);
    graph.add_node(when)
}
