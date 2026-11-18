//! A soak: a long run of frames with things changing on a script, which must
//! leave what the runtime holds - its GPU objects and their bytes, its cache
//! store's entries and bytes - no bigger in its second half than in its
//! first. What an hour-long show would reveal, in seconds.

use super::{advance, clock_of_test_frame};
use crate::Result;
use crate::apply_variable_overrides::apply_variable_overrides;
use crate::test_definition::{Soak, TestInputs};
use runtime::{HeldResources, Runtime, Simulation};
use utils::{ResultExt, user_error};
use variables::prelude::Blackboard;

/// What the cache store may hold during a soak. It keeps what it can until
/// its budget, by design, so on the machine's budget it grows for as long as
/// a soak lasts; capped, it must plateau, and whatever grows still is held
/// outside its control.
const SOAK_CACHE_BUDGET_IN_BYTES: u64 = 4 << 20;

/// Runs the frames up to `target_frame`, the soak's script applied at each
/// cycle's start, then verifies nothing grew. The target frame itself is
/// left to the caller, at the variant's own size, with the variables the last
/// cycle set.
pub(super) fn run_soak(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
    inputs: &TestInputs,
    soak: &Soak,
    current_frame: &mut u32,
    target_frame: u32,
) -> Result<()> {
    runtime.set_memory_budget_override(Some(SOAK_CACHE_BUDGET_IN_BYTES));
    let soaked = soak_frames(
        runtime,
        simulation,
        blackboard,
        inputs,
        soak,
        current_frame,
        target_frame,
    );
    runtime.set_memory_budget_override(None);
    verify_plateau(&soaked?)
}

/// The frames of the soak, and what the runtime held at each cycle's end.
fn soak_frames(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
    inputs: &TestInputs,
    soak: &Soak,
    current_frame: &mut u32,
    target_frame: u32,
) -> Result<Vec<HeldResources>> {
    let mut cycled_inputs = inputs.clone();
    // At the end of each cycle, when it has made all it makes.
    let mut samples = Vec::new();
    while *current_frame < target_frame {
        let frame = *current_frame;
        if frame > 0 && frame.is_multiple_of(soak.every) {
            samples.push(runtime.held_resources());
            let cycle = (frame / soak.every) as usize;
            if let Some(variables) = cycled(&soak.variables, cycle) {
                apply_variable_overrides(blackboard, variables)
                    .with_context(|| format!("applying the soak's variables on frame {frame}"))?;
            }
            if let (Some(_), Some(size)) = (inputs.render_size, cycled(&soak.sizes, cycle)) {
                cycled_inputs.render_size = Some(*size);
            }
            // Its time goes on: what a restart empties is its states.
            if soak.restart {
                simulation.restart();
            }
        }
        advance(
            runtime,
            simulation,
            blackboard,
            &cycled_inputs,
            &clock_of_test_frame(frame),
            None,
        )
        .with_context(|| format!("Failed on soak frame {frame}"))?;
        *current_frame += 1;
    }
    Ok(samples)
}

fn cycled<T>(items: &[T], cycle: usize) -> Option<&T> {
    items.get(cycle.checked_rem(items.len())?)
}

/// Errs naming each gauge whose second half peaks above its first: what
/// leaks grows for ever, what is only busy peaks within a cycle and repeats.
fn verify_plateau(samples: &[HeldResources]) -> Result<()> {
    let (first, second) = samples.split_at(samples.len() / 2);
    let peaks = |half: &[HeldResources]| {
        half.iter()
            .map(HeldResources::gauges)
            .reduce(|peaks, gauges| {
                std::array::from_fn(|index| {
                    let ((name, peak), (_, value)) = (peaks[index], gauges[index]);
                    (name, peak.max(value))
                })
            })
    };
    let (Some(first), Some(second)) = (peaks(first), peaks(second)) else {
        return Ok(());
    };
    let grown: Vec<String> = first
        .into_iter()
        .zip(second)
        .filter(|((_, first_peak), (_, second_peak))| second_peak > first_peak)
        .map(|((name, first_peak), (_, second_peak))| {
            format!(
                "{name} grew: {first_peak} at most in the first half, {second_peak} in the second"
            )
        })
        .collect();
    if grown.is_empty() {
        return Ok(());
    }
    Err(user_error!("{}", grown.join("; ")).fix(
        "something is kept cycle after cycle: run the graph in the editor and watch what grows in `runtime.resources`",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::{CacheReport, GpuResourceReport};

    fn holding(textures: u64) -> HeldResources {
        HeldResources {
            gpu: GpuResourceReport {
                textures,
                ..GpuResourceReport::default()
            },
            cache: CacheReport::default(),
        }
    }

    /// A gauge busy within each cycle plateaus; one that keeps rising leaks.
    #[test]
    fn a_repeating_peak_plateaus_and_a_rising_one_does_not() {
        let repeating: Vec<HeldResources> = (0..20).map(|cycle| holding(1 + cycle % 4)).collect();
        assert!(verify_plateau(&repeating).is_ok());
        let rising: Vec<HeldResources> = (0..20).map(holding).collect();
        assert!(verify_plateau(&rising).is_err());
    }
}
