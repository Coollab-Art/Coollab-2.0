import builtin::footprint::footprint;

/// `step(edge, x)` softened over one footprint: 0 below `edge`, 1 above it, a ramp one footprint
/// wide between. What drawing a shape calls, `antialiased_step(0.0, -distance)`. It takes no
/// derivative, so it composes anywhere, a particle rule included. The floor guards against a
/// degenerate footprint.
fn antialiased_step(edge: f32, x: f32) -> f32 {
    return clamp((x - edge) / max(footprint(), 1e-6) + 0.5, 0.0, 1.0);
}
