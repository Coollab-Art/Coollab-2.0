// The shapes of a particle system's particles, as a parameter playing `particle_shape` holds them:
// `particle_shape == SQUARE`.

/// The ellipse a particle's `size` bounds; for its physics, the circle of its largest side.
const DISK: u32 = 0u;
/// The square a particle's `size` bounds, a rectangle when its sides differ.
const SQUARE: u32 = 1u;
