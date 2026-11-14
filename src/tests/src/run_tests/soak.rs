//! A soak: a long run of frames with things changing on a script, which must
//! leave what the runtime holds - live textures and buffers, their bytes, the
//! cache store's - no bigger in its second half than in its first. What an
//! hour-long show would reveal, in seconds.

use super::advance;
use crate::Result;
use crate::apply_variable_overrides::apply_variable_overrides;
use crate::test_definition::Soak;
use runtime::{Runtime, Simulation};
use utils::{ImageSize, ResultExt, user_error};
use variables::prelude::Blackboard;

/// Runs the frames up to `target_frame`, the soak's script applied at each
/// cycle's start, then verifies nothing grew.
pub(super) fn run_soak(
    runtime: &mut Runtime,
    simulation: &mut Simulation,
    blackboard: &mut Blackboard,
    render_size: Option<ImageSize>,
    soak: &Soak,
    current_frame: &mut u32,
    target_frame: u32,
) -> Result<()> {
    let mut size = render_size;
    let mut samples = Vec::new();
    while *current_frame < target_frame {
        let frame = *current_frame;
        if frame > 0 && frame.is_multiple_of(soak.every) {
            let cycle = (frame / soak.every) as usize;
            if let Some(variables) = cycled(&soak.variables, cycle) {
                apply_variable_overrides(blackboard, variables)
                    .with_context(|| format!("applying the soak's variables on frame {frame}"))?;
            }
            if let (Some(_), Some([width, height])) = (render_size, cycled(&soak.sizes, cycle)) {
                size = Some(ImageSize::new(*width, *height)?);
            }
            if soak.restart {
                simulation.restart();
            }
        }
        advance(runtime, simulation, blackboard, size, None)
            .with_context(|| format!("Failed on soak frame {frame}"))?;
        samples.push(Gauges::now(runtime));
        *current_frame += 1;
    }
    verify_plateau(&samples)
}

fn cycled<T>(items: &[T], cycle: usize) -> Option<&T> {
    items.get(cycle.checked_rem(items.len())?)
}

/// One of the gauges, read off a sample.
type Gauge = fn(&Gauges) -> u64;

/// What the runtime holds after a frame.
#[derive(Debug, Clone, Copy)]
struct Gauges {
    live_textures: u64,
    live_buffers: u64,
    texture_bytes: u64,
    buffer_bytes: u64,
    cache_vram_bytes: u64,
}

impl Gauges {
    fn now(runtime: &Runtime) -> Self {
        let report = runtime.gpu_resource_report();
        Self {
            live_textures: report.textures,
            live_buffers: report.buffers,
            texture_bytes: report.texture_bytes,
            buffer_bytes: report.buffer_bytes,
            cache_vram_bytes: runtime.cache_bytes_in_use().vram,
        }
    }
}

/// Errs naming each gauge whose second half peaks above its first: what
/// leaks grows for ever, what is only busy peaks within a cycle and repeats.
fn verify_plateau(samples: &[Gauges]) -> Result<()> {
    let (first, second) = samples.split_at(samples.len() / 2);
    let gauges: [(&str, Gauge); 5] = [
        ("live textures", |gauges| gauges.live_textures),
        ("live buffers", |gauges| gauges.live_buffers),
        ("texture bytes", |gauges| gauges.texture_bytes),
        ("buffer bytes", |gauges| gauges.buffer_bytes),
        ("cache store VRAM bytes", |gauges| gauges.cache_vram_bytes),
    ];
    let peak = |half: &[Gauges], gauge: Gauge| half.iter().map(gauge).max().unwrap_or(0);
    let grown: Vec<String> = gauges
        .iter()
        .filter(|(_, gauge)| peak(second, *gauge) > peak(first, *gauge))
        .map(|(name, gauge)| {
            format!(
                "{name} grew: {} at most in the first half, {} in the second",
                peak(first, *gauge),
                peak(second, *gauge)
            )
        })
        .collect();
    if grown.is_empty() {
        return Ok(());
    }
    Err(user_error!("{}", grown.join("; "))
        .fix("something is kept frame after frame: a leak to find"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gauges(live_textures: u64) -> Gauges {
        Gauges {
            live_textures,
            live_buffers: 1,
            texture_bytes: 1,
            buffer_bytes: 1,
            cache_vram_bytes: 1,
        }
    }

    /// A gauge busy within each cycle plateaus; one that keeps rising leaks.
    #[test]
    fn a_repeating_peak_plateaus_and_a_rising_one_does_not() {
        let repeating: Vec<Gauges> = (0..20).map(|frame| gauges(1 + frame % 4)).collect();
        assert!(verify_plateau(&repeating).is_ok());
        let rising: Vec<Gauges> = (0..20).map(gauges).collect();
        assert!(verify_plateau(&rising).is_err());
    }
}
