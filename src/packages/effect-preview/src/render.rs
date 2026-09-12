//! Running an effect for as many frames as its preview needs.

use glam::DVec4;
use runtime::Runtime;
use runtime::register_system_variables;
use std::collections::HashMap;
use utils::{ImageSize, Result};
use values::prelude::*;
use variables::prelude::*;

/// Which preview an effect gets. Nothing here says what *animates* it: the clock
/// advances, and what an effect reads off it is its own business.
pub enum PreviewKind {
    /// One image, captured once the clock has reached `frame`.
    Still { frame: u32 },
    /// Frames as they come - a generator or a feedback effect running forward.
    Animated { frames: u32, start_frame: u32 },
    /// Frames as they come, then cross-faded back into the first one and held, so
    /// the clip loops. Most time-driven effects never return to their starting
    /// state on their own - a diffusion, a simulation, a drifting noise - so
    /// without this their preview jump-cuts every time it repeats.
    Looping {
        frames: u32,
        start_frame: u32,
        fade_frames: u32,
        hold_frames: u32,
    },
    /// A transition swept 0 -> 1 -> 0, which wants two things the plain forward
    /// case does not: the turning points held so each picture settles before the
    /// sweep reverses, and the duplicate frame at the loop point dropped.
    ///
    /// The sweep itself is the caller's business - drive `progress` with
    /// `compiler::isf::ProgressDrive::Clock { ping_pong: true }` over the same
    /// `frames`, or the hold lands somewhere arbitrary.
    PingPong { frames: u32, hold_frames: u32 },
}

pub enum Preview {
    Still(image::RgbaImage),
    Animation(Vec<image::RgbaImage>),
}

/// Run a compiled effect and hand back what a viewer should see.
///
/// `fps` is the rate the clock steps at *and* the rate the result is meant to be
/// played at - one number, so a preview runs at the speed a viewer will see it.
/// Two rates would silently turn every time-driven preview into slow motion.
///
/// `overrides` sets float inputs by name; a name matching nothing is an error
/// rather than a no-op, since ignoring it would silently render the default.
pub fn render_preview(
    runtime: &mut Runtime,
    desc: &runtime::operations::prelude::RtFunctionDesc,
    kind: PreviewKind,
    size: ImageSize,
    fps: u32,
    overrides: &HashMap<String, f64>,
) -> Result<Preview> {
    let mut blackboard = preview_blackboard(desc, fps);
    apply_overrides(&mut blackboard, overrides)?;
    runtime.set_rt_function(desc)?;

    let (start_frame, wanted) = match kind {
        PreviewKind::Still { frame } => (frame, 1),
        PreviewKind::Animated {
            frames,
            start_frame,
        } => (start_frame, frames.max(1)),
        PreviewKind::PingPong { frames, .. } => (0, frames.max(3)),
        PreviewKind::Looping {
            frames,
            start_frame,
            ..
        } => (start_frame, frames.max(2)),
    };

    // Frames before the first wanted one still have to be rendered: a feedback
    // effect or a simulation only reaches frame N by way of the ones before it.
    let mut frames = Vec::with_capacity(wanted as usize);
    for frame in 0..start_frame + wanted {
        runtime.update_variables(&mut blackboard)?;
        let image_data = runtime.render(&blackboard, size)?;
        if frame >= start_frame {
            frames.push(runtime.to_cpu_image_rgba8(&image_data)?);
        }
    }

    match kind {
        PreviewKind::Still { .. } => frames
            .pop()
            .map(Preview::Still)
            .ok_or_else(|| "rendered no frames".to_owned().into()),
        PreviewKind::Animated { .. } => Ok(Preview::Animation(frames)),
        PreviewKind::PingPong { hold_frames, .. } => {
            Ok(Preview::Animation(hold_turning_points(frames, hold_frames)))
        }
        PreviewKind::Looping {
            fade_frames,
            hold_frames,
            ..
        } => Ok(Preview::Animation(fade_back_to_first(
            frames,
            fade_frames,
            hold_frames,
        ))),
    }
}

/// Cross-fade the tail back into the first frame, then hold it, so the clip can
/// repeat without a jump. The fade is over the *end* of the run rather than a
/// separate outro, so nothing is added to the middle of the effect - the last
/// `fade_frames` dissolve towards where they started, and the hold gives that
/// resolved picture a moment before the loop begins again.
fn fade_back_to_first(
    mut frames: Vec<image::RgbaImage>,
    fade_frames: u32,
    hold_frames: u32,
) -> Vec<image::RgbaImage> {
    let Some(first) = frames.first().cloned() else {
        return frames;
    };
    // Never eat the whole run: something has to be left showing the effect.
    let fade = (fade_frames as usize).min(frames.len().saturating_sub(1));

    let tail_start = frames.len() - fade;
    for (step, frame) in frames[tail_start..].iter_mut().enumerate() {
        // Reaches 1 on the last frame, so it lands exactly on `first` and the
        // hold that follows is a continuation rather than a cut.
        let towards_first = (step + 1) as f32 / fade as f32;
        blend_towards(frame, &first, towards_first);
    }
    frames.extend(std::iter::repeat_n(first, hold_frames as usize));
    frames
}

fn blend_towards(frame: &mut image::RgbaImage, target: &image::RgbaImage, amount: f32) {
    for (pixel, target_pixel) in frame.pixels_mut().zip(target.pixels()) {
        for channel in 0..4 {
            let from = pixel[channel] as f32;
            let to = target_pixel[channel] as f32;
            pixel[channel] = (from + (to - from) * amount).round() as u8;
        }
    }
}

/// Hold a 0 -> 1 -> 0 sweep still at each end, so the finished picture is legible
/// before the sweep runs back.
///
/// The dwell at the *start* of the sweep goes at the end of the sequence, not the
/// beginning: a preview rests on its first frame, so leading hold frames would
/// only repeat the picture already on screen and delay the movement a viewer just
/// asked for. Coming round the loop, that tail plays before frame 0 returns.
fn hold_turning_points(frames: Vec<image::RgbaImage>, hold_frames: u32) -> Vec<image::RgbaImage> {
    // The sweep is inclusive of both ends, so its last frame repeats its first
    // (both are progress 0) - keeping it would stutter at the loop point.
    let Some((last, rising_and_falling)) = frames.split_last() else {
        return frames;
    };
    let _ = last;
    let peak = rising_and_falling.len() / 2;
    let hold = hold_frames as usize;

    let mut held = Vec::with_capacity(rising_and_falling.len() + 2 * hold);
    held.extend_from_slice(&rising_and_falling[..peak]);
    held.extend(std::iter::repeat_n(rising_and_falling[peak].clone(), hold));
    held.extend_from_slice(&rising_and_falling[peak + 1..]);
    held.extend(std::iter::repeat_n(rising_and_falling[0].clone(), hold));
    held
}

/// Pins the clock and the date so a preview is reproducible: regenerating a
/// thumbnail has to give back the same picture it did last time. Mirrors what the
/// snapshot tests do, so a preview and a reference frame agree about when they
/// are.
fn preview_blackboard(desc: &runtime::operations::prelude::RtFunctionDesc, fps: u32) -> Blackboard {
    let mut blackboard = Blackboard::default();
    register_system_variables(&mut blackboard);
    for (id, variable) in desc.all_variables() {
        blackboard.register(id.clone(), variable.clone());
    }
    blackboard.for_each_mut(&mut |_, named_variable| match &mut named_variable.value {
        ValueWithMetadata::Date(value, metadata) => {
            *value = DateValue(DVec4::new(2026.0, 1.0, 15.0, 43200.0 /* noon */));
            metadata.auto_update = false;
        }
        ValueWithMetadata::Time(_, metadata) => {
            metadata.timestep = TimestepMode::fixed_from_seconds(1.0 / fps.max(1) as f32);
        }
        _ => {}
    });
    blackboard
}

/// Sets float inputs by their display name - which is an ISF input's `LABEL`
/// when it declared one, else its `NAME`.
fn apply_overrides(blackboard: &mut Blackboard, overrides: &HashMap<String, f64>) -> Result<()> {
    let mut float_inputs: Vec<String> = Vec::new();
    blackboard.for_each_mut(&mut |_, named_variable| {
        if let ValueWithMetadata::Float(value, _) = &mut named_variable.value {
            float_inputs.push(named_variable.name.clone());
            if let Some(wanted) = overrides.get(&named_variable.name) {
                *value = FloatValue(*wanted);
            }
        }
    });

    if let Some(unknown) = overrides.keys().find(|name| !float_inputs.contains(name)) {
        float_inputs.sort();
        return Err(format!(
            "no float input called '{unknown}'. This effect has: {}",
            float_inputs.join(", ")
        )
        .into());
    }
    Ok(())
}
