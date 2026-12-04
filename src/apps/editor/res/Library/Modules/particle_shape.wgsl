// The shapes of a particle system's particles, as a parameter playing `particle_shape` holds them:
// `particle_shape == BOX`.

/// The ellipse a particle's `size` bounds; for its physics, the circle of its largest side.
const DISK: u32 = 0u;
/// The rectangle, or box, of sides a particle's `size`.
const BOX: u32 = 1u;
