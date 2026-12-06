//! `pack_with_its_renderers`'s two fountains, neither bringing its renderer: the host, placing
//! none of its own, draws with its default Sprites (drawing the scene's Disk nearly crisp), not
//! the fountains' soft ones.

use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    super::pack_with_its_renderers::project(false)
}
