use crate::prelude::*;
use slots::prelude::{NumberValue, Value};
use utils::Clamped;

/// How loud an amplitude is, from 0 at `floor_in_decibels` to 1 at full scale (0 dB), moved from
/// `previous` towards it over the step: rising with the time constant `attack`, falling with
/// `release`; a step of no duration keeps `previous`. A `previous` that is no level - out of 0 to
/// 1, as the state's seed is - is none yet: the level is its target at once, so it reads from the
/// first step. What else is no finite number reads as nothing: an amplitude as silence, a floor as
/// a level of 0.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSmoothedLevel {
    pub amplitude: InputPin<DtyNumber>,
    pub previous: InputPin<DtyNumber>,
    pub floor_in_decibels: InputPin<DtyNumber>,
    pub attack: InputPin<DtyDuration>,
    pub release: InputPin<DtyDuration>,
    pub frame_delta: InputPin<DtyDuration>,
}

impl Execute for OpSmoothedLevel {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let smoothing = Smoothing::resolve(
            ctx,
            &self.floor_in_decibels,
            &self.attack,
            &self.release,
            &self.frame_delta,
        )?;
        let amplitude = ctx.resolve(&self.amplitude)?.0;
        let previous = ctx.resolve(&self.previous)?.0;
        Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::Number(
            NumberValue(smoothing.level(amplitude, previous)),
        ))]))
    }
}

impl OpTraits for OpSmoothedLevel {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}

/// [`OpSmoothedLevel`] for each element of a buffer of amplitudes, in F32: a spectrum's bins. A
/// `previous` of another length (the state's seed, empty, or a spectrum's of another length, at
/// another sample rate) holds no level yet.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpSmoothedLevels {
    pub amplitudes: InputPin<DtyBuffer<DtyNumber>>,
    pub previous: InputPin<DtyBuffer<DtyNumber>>,
    pub floor_in_decibels: InputPin<DtyNumber>,
    pub attack: InputPin<DtyDuration>,
    pub release: InputPin<DtyDuration>,
    pub frame_delta: InputPin<DtyDuration>,
}

impl Execute for OpSmoothedLevels {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let smoothing = Smoothing::resolve(
            ctx,
            &self.floor_in_decibels,
            &self.attack,
            &self.release,
            &self.frame_delta,
        )?;
        let amplitudes = ctx.resolve(&self.amplitudes)?;
        let previous = ctx.resolve(&self.previous)?;
        let levels = smoothing.levels(amplitudes.elements::<f32>()?, previous.elements::<f32>()?);
        Ok(ExecuteOutcome::Ready(vec![Data::Buffer(
            BufferData::from_cpu(ctx.output_key(0), levels),
        )]))
    }
}

impl OpTraits for OpSmoothedLevels {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        unsupported: || None,
    };
}

#[derive(Debug, Clone, Copy)]
struct Smoothing {
    floor_in_decibels: f64,
    attack_in_seconds: f64,
    release_in_seconds: f64,
    frame_delta_in_seconds: f64,
}

impl Smoothing {
    /// The smoothing an op's pins say.
    fn resolve(
        ctx: &mut GpuContext,
        floor_in_decibels: &InputPin<DtyNumber>,
        attack: &InputPin<DtyDuration>,
        release: &InputPin<DtyDuration>,
        frame_delta: &InputPin<DtyDuration>,
    ) -> Result<Self> {
        Ok(Self {
            floor_in_decibels: ctx.resolve(floor_in_decibels)?.0,
            attack_in_seconds: ctx.resolve(attack)?.in_seconds_f64(),
            release_in_seconds: ctx.resolve(release)?.in_seconds_f64(),
            frame_delta_in_seconds: ctx.resolve(frame_delta)?.in_seconds_f64(),
        })
    }

    fn levels(self, amplitudes: &[f32], previous: &[f32]) -> Vec<f32> {
        let previous_of = |index: usize| {
            let previous = previous
                .get(index)
                .filter(|_| previous.len() == amplitudes.len());
            previous.map_or(f64::NAN, |previous| f64::from(*previous))
        };
        (amplitudes.iter().enumerate())
            .map(|(index, amplitude)| self.level(f64::from(*amplitude), previous_of(index)) as f32)
            .collect()
    }

    fn level(self, amplitude: f64, previous: f64) -> f64 {
        let target = level_of(amplitude, self.floor_in_decibels);
        if !(0.0..=1.0).contains(&previous) {
            return target;
        }
        let time_constant = if target > previous {
            self.attack_in_seconds
        } else {
            self.release_in_seconds
        };
        let step = self.frame_delta_in_seconds.max(0.0);
        let progress = if time_constant <= 0.0 {
            if step > 0.0 { 1.0 } else { 0.0 }
        } else {
            1.0 - (-step / time_constant).exp()
        };
        previous + (target - previous) * progress
    }
}

/// `amplitude` in decibels, mapped from `floor_in_decibels` to 0 dB onto 0 to 1.
fn level_of(amplitude: f64, floor_in_decibels: f64) -> f64 {
    if !amplitude.is_finite() || !floor_in_decibels.is_finite() {
        return 0.0;
    }
    let decibels = 20.0 * amplitude.abs().max(f64::MIN_POSITIVE).log10();
    if floor_in_decibels >= 0.0 {
        return if decibels >= floor_in_decibels {
            1.0
        } else {
            0.0
        };
    }
    ((decibels - floor_in_decibels) / -floor_in_decibels).clamped(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTANT: Smoothing = Smoothing {
        floor_in_decibels: -60.0,
        attack_in_seconds: 0.0,
        release_in_seconds: 0.0,
        frame_delta_in_seconds: 1.0 / 60.0,
    };

    #[test]
    fn full_scale_is_1_and_the_floor_0() {
        assert_eq!(INSTANT.level(1.0, 0.0), 1.0);
        assert_eq!(INSTANT.level(0.001, 0.5), 0.0);
        assert_eq!(INSTANT.level(0.0, 0.5), 0.0);
        assert!((INSTANT.level(10.0_f64.powf(-30.0 / 20.0), 0.0) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_step_of_no_duration_keeps_the_previous_level() {
        let paused = Smoothing {
            frame_delta_in_seconds: 0.0,
            ..INSTANT
        };
        assert_eq!(paused.level(1.0, 0.25), 0.25);
    }

    /// A slow release falls a little each step; a fast attack rises at once.
    #[test]
    fn it_rises_with_the_attack_and_falls_with_the_release() {
        let smoothing = Smoothing {
            attack_in_seconds: 0.0,
            release_in_seconds: 1.0,
            ..INSTANT
        };
        assert_eq!(smoothing.level(1.0, 0.0), 1.0);
        let fallen = smoothing.level(0.0, 1.0);
        assert!(fallen < 1.0 && fallen > 0.95, "{fallen}");
        // One time constant brings it 63% of the way.
        let after_a_second = Smoothing {
            frame_delta_in_seconds: 1.0,
            ..smoothing
        }
        .level(0.0, 1.0);
        assert!((after_a_second - (-1.0_f64).exp()).abs() < 1e-9);
    }

    #[test]
    fn what_is_no_finite_number_reads_as_nothing() {
        assert_eq!(INSTANT.level(f64::NAN, 0.5), 0.0);
        assert_eq!(INSTANT.level(f64::INFINITY, 0.5), 0.0);
        let no_floor = Smoothing {
            floor_in_decibels: f64::NAN,
            ..INSTANT
        };
        assert_eq!(no_floor.level(1.0, 0.5), 0.0);
    }

    /// The first step, of no duration, reads the level heard rather than 0, from the seed that
    /// is no level: a number out of 0 to 1, or levels of another length.
    #[test]
    fn no_level_yet_takes_the_target_at_once() {
        let first = Smoothing {
            frame_delta_in_seconds: 0.0,
            attack_in_seconds: 1.0,
            ..INSTANT
        };
        for seed in [-1.0, f64::NAN, 2.0] {
            assert_eq!(first.level(1.0, seed), 1.0, "{seed}");
        }
        assert_eq!(first.levels(&[1.0, 1.0], &[]), [1.0, 1.0]);
        assert_eq!(first.levels(&[1.0, 1.0], &[0.5, 0.25]), [0.5, 0.25]);
    }
}
