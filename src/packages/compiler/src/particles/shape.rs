//! How a particle system's shape (`slots::ParticleShape`) reaches its rules.

use slots::ParticleShape;

/// The WGSL declaring `PARTICLE_SHAPE_IS_BOX` for `shape`, which a physical rule branches on.
pub(super) fn shape_declaration_wgsl(shape: ParticleShape) -> String {
    format!(
        "const PARTICLE_SHAPE_IS_BOX = {};\n",
        shape == ParticleShape::Box
    )
}
