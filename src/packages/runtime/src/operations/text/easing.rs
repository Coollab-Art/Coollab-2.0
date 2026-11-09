use values::prelude::RichChar;

/// Calls `animate` on each character of `text` with its eased progress
/// (`staggered_ease_out_cubic`). Whitespace is skipped, and not counted, so
/// the stagger stays visually consistent across spaces.
pub fn animate_staggered(
    text: &mut [RichChar],
    time: f32,
    duration: f32,
    delay_per_char: f32,
    mut animate: impl FnMut(&mut RichChar, f32),
) {
    let visible = text
        .iter_mut()
        .filter(|rich_char| !rich_char.character.is_whitespace());
    for (char_index, rich_char) in visible.enumerate() {
        let ease = staggered_ease_out_cubic(time, duration, delay_per_char, char_index);
        animate(rich_char, ease);
    }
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
        (local_t / duration).clamp(0.0, 1.0)
    } else if local_t >= 0.0 {
        1.0
    } else {
        0.0
    };
    let t1 = 1.0 - progress;
    1.0 - t1 * t1 * t1
}
