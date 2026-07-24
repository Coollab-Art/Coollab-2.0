use crate::prelude::*;
use values::prelude::*;

/// Which scalar of a `Time` value to extract.
#[derive(Debug, Clone, Copy)]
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
#[derive(Debug, Clone, Copy)]
pub enum TimeUnit {
    Seconds,
    Milliseconds,
}

#[derive(Debug, Clone)]
pub struct OpConvertTimeToFloatDesc {
    pub label: Option<String>,
    pub input: InputPin<DtyTime>,
    pub component: TimeComponent,
    pub unit: TimeUnit,
}

impl OpConvertTimeToFloatDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.input.from]
    }
}

pub type OpConvertTimeToFloat = OpConvertTimeToFloatDesc;

impl Operation for OpConvertTimeToFloatDesc {
    fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("Time to Float")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let value = ctx.resolve_value(self.input.from)?;
        let Value::Time(time) = &value else {
            return Err(format!(
                "Time-to-Float expects a Time input, got {:?}",
                DataType::of_value(&value)
            )
            .into());
        };
        Ok(vec![Data::Value(Value::Float(FloatValue(
            time_component_as_f32(time, self.component, self.unit),
        )))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Cpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.inputs())
    }
}

fn time_component_as_f32(time: &TimeValue, component: TimeComponent, unit: TimeUnit) -> f32 {
    match component {
        TimeComponent::Time => in_unit(time.time_in_seconds_f64(), unit),
        TimeComponent::DeltaTime => in_unit(time.delta_time_in_seconds_f64(), unit),
        // Frames per unit of time: Hz for seconds, frames-per-ms for milliseconds.
        TimeComponent::FrameRate => 1. / in_unit(time.delta_time_in_seconds_f64(), unit),
    }
}

fn in_unit(seconds: f64, unit: TimeUnit) -> f32 {
    // Precision loss only happens here, at the f32 boundary.
    match unit {
        TimeUnit::Seconds => seconds as f32,
        TimeUnit::Milliseconds => (seconds * 1_000.) as f32,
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
            time_component_as_f32(&time, TimeComponent::Time, TimeUnit::Seconds),
            1.5
        );
        assert_eq!(
            time_component_as_f32(&time, TimeComponent::Time, TimeUnit::Milliseconds),
            1500.
        );
    }

    #[test]
    fn frame_rate_is_the_inverse_of_delta_time() {
        let time = time_after(250_000_000); // first update: delta = 0.25s
        assert_eq!(
            time_component_as_f32(&time, TimeComponent::DeltaTime, TimeUnit::Seconds),
            0.25
        );
        assert_eq!(
            time_component_as_f32(&time, TimeComponent::FrameRate, TimeUnit::Seconds),
            4.
        );
        // Milliseconds bases the rate on delta-in-ms: 0.25s = 250ms -> 1/250.
        assert_eq!(
            time_component_as_f32(&time, TimeComponent::FrameRate, TimeUnit::Milliseconds),
            1. / 250.
        );
    }
}
