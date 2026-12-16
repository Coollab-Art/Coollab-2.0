use crate::prelude::*;
use slots::prelude::{RichChar, RichTextValue, Value};
use utils::Clamped;

/// The output of a text animation op: `text` with `animate` called on each
/// of its characters with its eased progress (`staggered_ease_out_cubic`),
/// the timing pins in seconds. Whitespace is skipped, and not counted, so the
/// stagger stays visually consistent across spaces.
pub fn animate_staggered(
    ctx: &GpuContext,
    text: &InputPin<DtyRichText>,
    current_time: &InputPin<DtyTimePoint>,
    duration: &InputPin<DtyDuration>,
    delay_per_char: &InputPin<DtyDuration>,
    mut animate: impl FnMut(&mut RichChar, f32),
) -> Result<ExecuteOutcome> {
    let RichTextValue(mut text) = ctx.resolve(text)?;
    let time_in_seconds = ctx.resolve(current_time)?.in_seconds_f64() as f32;
    let duration = ctx.resolve(duration)?.in_seconds_f64() as f32;
    let delay_per_char = ctx.resolve(delay_per_char)?.in_seconds_f64() as f32;
    let visible = text
        .iter_mut()
        .filter(|rich_char| !rich_char.character.is_whitespace());
    for (char_index, rich_char) in visible.enumerate() {
        let ease = staggered_ease_out_cubic(time_in_seconds, duration, delay_per_char, char_index);
        animate(rich_char, ease);
    }
    Ok(ExecuteOutcome::Ready(vec![Data::Value(Value::RichText(
        RichTextValue(text),
    ))]))
}

/// The easing of the text animation ops: each character starts
/// `char_index * delay_per_char` seconds after the global time origin, then
/// progresses over `duration` seconds with an ease-out cubic (fast at start,
/// decelerates to a stop; monotonically increasing, no overshoot - so no
/// trembling). Returns the eased progress in `[0, 1]`. A non-positive duration
/// degenerates to a step function.
fn staggered_ease_out_cubic(
    time: f32,
    duration: f32,
    delay_per_char: f32,
    char_index: usize,
) -> f32 {
    let local_t = time - (char_index as f32) * delay_per_char;
    let progress = if duration > 0.0 {
        (local_t / duration).clamped(0.0, 1.0)
    } else if local_t >= 0.0 {
        1.0
    } else {
        0.0
    };
    let t1 = 1.0 - progress;
    1.0 - t1 * t1 * t1
}
