use crate::prelude::*;
use values::prelude::*;

/// Which scalar of a `Time` value to extract.
#[derive(Debug, Clone, Copy, Hash)]
pub enum TimeComponent {
    Time,
    DeltaTime,
    // TODO(Time) FrameRate derives a new quantity (1/delta) rather than
    // re-expressing the time value, so it isn't really a *conversion*. Parked
    // here to keep the Convert redesign small; a focused Time pass should give
    // it its own derived-value node. See `120-Convert Redesign.md`.
    FrameRate,
}

/// The unit of the produced float, applied to every component: it scales the
/// value for `Time`/`DeltaTime` and sets the rate's time base for `FrameRate`
/// (Hz for seconds, frames-per-ms for milliseconds). No `Default` - each caller
/// states the unit it wants.
#[derive(Debug, Clone, Copy, Hash)]
pub enum TimeUnit {
    Seconds,
    Milliseconds,
}

#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpConvertTimeToFloat {
    pub label: Option<String>,
    pub time: InputPin<DtyTime>,
    pub component: TimeComponent,
    pub unit: TimeUnit,
}

impl Execute for OpConvertTimeToFloat {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let time = ctx.resolve(&self.time)?;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Float(
            FloatValue(time_component_as_f64(&time, self.component, self.unit)),
        ))]))
    }
}

impl OpTraits for OpConvertTimeToFloat {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        key_kind: |_| KeyKind::Pure,
        config_key: |op, _| Ok(Key::of(op)),
        call_slots: |_, _| Ok(CallSlots::None),
        predicted_calls: |_, _, _| Ok(PredictedCalls::Known(Vec::new())),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

fn time_component_as_f64(time: &TimeValue, component: TimeComponent, unit: TimeUnit) -> f64 {
    match component {
        TimeComponent::Time => in_unit(time.time_in_seconds_f64(), unit),
        TimeComponent::DeltaTime => in_unit(time.delta_time_in_seconds_f64(), unit),
        // Frames per unit of time: Hz for seconds, frames-per-ms for milliseconds.
        TimeComponent::FrameRate => 1. / in_unit(time.delta_time_in_seconds_f64(), unit),
    }
}

fn in_unit(seconds: f64, unit: TimeUnit) -> f64 {
    match unit {
        TimeUnit::Seconds => seconds,
        TimeUnit::Milliseconds => seconds * 1_000.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time_after(nanoseconds: i64) -> TimeValue {
        let mut time = TimeValue::ZERO;
        time.set_time_in_nanoseconds_i64(nanoseconds);
        time
    }

    #[test]
    fn extracts_time_in_the_requested_unit() {
        let time = time_after(1_500_000_000); // 1.5s
        assert_eq!(
            time_component_as_f64(&time, TimeComponent::Time, TimeUnit::Seconds),
            1.5
        );
        assert_eq!(
            time_component_as_f64(&time, TimeComponent::Time, TimeUnit::Milliseconds),
            1500.
        );
    }

    #[test]
    fn frame_rate_is_the_inverse_of_delta_time() {
        let time = time_after(250_000_000); // first update: delta = 0.25s
        assert_eq!(
            time_component_as_f64(&time, TimeComponent::DeltaTime, TimeUnit::Seconds),
            0.25
        );
        assert_eq!(
            time_component_as_f64(&time, TimeComponent::FrameRate, TimeUnit::Seconds),
            4.
        );
        // Milliseconds bases the rate on delta-in-ms: 0.25s = 250ms -> 1/250.
        assert_eq!(
            time_component_as_f64(&time, TimeComponent::FrameRate, TimeUnit::Milliseconds),
            1. / 250.
        );
    }
}
