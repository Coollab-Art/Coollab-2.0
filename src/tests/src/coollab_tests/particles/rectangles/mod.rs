//! `ellipses`'s Table in a particle scene of boxes: the default sprites draw each particle as the
//! rectangle of sides its size, axis-aligned, its edges crisp - the shape the scene's setting
//! gives its renderers, which no wire overrides.

use crate::Result;
use crate::coollab_tests::Project;
use compiler::particles::ParticleShape;

pub fn test() -> Result<Project> {
    super::ellipses::project(ParticleShape::Box)
}
