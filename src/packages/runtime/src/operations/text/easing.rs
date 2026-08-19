/// The easing shared by the text animation ops: each character starts
/// `char_index * delay_per_char` seconds after the global time origin, then
/// progresses over `duration` seconds with an ease-out cubic (fast at start,
/// decelerates to a stop; monotonically increasing, no overshoot - so no
/// trembling). Returns the eased progress in `[0, 1]`. A non-positive duration
/// degenerates to a step function.
pub fn staggered_ease_out_cubic(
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
