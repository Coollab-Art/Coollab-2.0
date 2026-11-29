//! The switcher of `switcher/selects_scene`, its scene switched every few
//! frames while the render size changes and the simulation restarts: a VJ set
//! of thousands of frames, in which nothing may pile up.

use crate::Result;
use crate::graph_tests::switcher::selects_scene;
use compiler::hir_graph::ErasedHirNode;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    selects_scene::test()
}
