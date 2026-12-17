//! A soak: a long run of frames with things changing on a script, which must
//! leave what the runtime holds - its GPU objects and their bytes, its cache
//! store's entries and bytes - no bigger in its second half than in its
//! first. What an hour-long show would reveal, in seconds.

use super::step_and_render;
use crate::Result;
use crate::test_definition::Soak;
use crate::test_inputs::TestArguments;
use runtime::{HeldResources, Runtime, Simulation};
use std::collections::BTreeMap;
use utils::{ResultExt, user_error};

/// What the cache store may hold during a soak. It keeps what it can until
/// its budget, by design, so on the machine's budget it grows for as long as
/// a soak lasts; capped, it must plateau, and whatever grows still is held
/// outside its control.
const SOAK_CACHE_BUDGET_IN_BYTES: u64 = 4 << 20;

/// The inputs `soak`'s cycles begun before `frame` set, by the frame each
/// begins on, for `TestArguments::resolve`: the first cycle, from frame 0,
/// runs at the variant's own.
pub(crate) fn cycle_inputs_before(
    soak: &Soak,
    frame: u32,
) -> BTreeMap<u32, &BTreeMap<String, serde_json::Value>> {
    if soak.every == 0 {
        return BTreeMap::new();
    }
    (soak.every..frame)
        .step_by(soak.every as usize)
        .filter_map(|begins| Some((begins, cycled(&soak.inputs, cycle_of(soak, begins))?)))
        .collect()
}

/// Runs the frames up to `target_frame`, `inputs` holding the soak's
/// cycles, each cycle at its render size, then verifies nothing grew. The
/// target frame itself is left to the caller, at the variant's own size.
pub(super) fn run_soak(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    (soak, inputs): (&Soak, &TestArguments),
    current_frame: &mut u32,
    target_frame: u32,
) -> Result<()> {
    runtime.set_memory_budget_override(Some(SOAK_CACHE_BUDGET_IN_BYTES));
    let samples = soak_frames(
        runtime,
        simulation,
        (soak, inputs),
        current_frame,
        target_frame,
    );
    runtime.set_memory_budget_override(None);
    verify_plateau(&samples?)
}

/// The frames of the soak, and what the runtime held at each cycle's end.
fn soak_frames(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    (soak, inputs): (&Soak, &TestArguments),
    current_frame: &mut u32,
    target_frame: u32,
) -> Result<Vec<HeldResources>> {
    let mut sized_inputs = inputs.clone();
    // At the end of each cycle, when it has made all it makes.
    let mut samples = Vec::new();
    while *current_frame < target_frame {
        let frame = *current_frame;
        if frame > 0 && frame.is_multiple_of(soak.every) {
            samples.push(runtime.held_resources());
            let cycle = cycle_of(soak, frame);
            if let (Some(_), Some(size)) = (inputs.render_size, cycled(&soak.sizes, cycle)) {
                sized_inputs.render_size = Some(*size);
            }
            // Its time goes on: what a restart empties is its states.
            if soak.restart {
                simulation.restart();
            }
        }
        step_and_render(runtime, simulation, &sized_inputs, frame, None)
            .with_context(|| format!("Failed on soak frame {frame}"))?;
        *current_frame += 1;
    }
    Ok(samples)
}

/// The cycle of `soak` frame `frame` is in.
fn cycle_of(soak: &Soak, frame: u32) -> usize {
    (frame / soak.every) as usize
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
