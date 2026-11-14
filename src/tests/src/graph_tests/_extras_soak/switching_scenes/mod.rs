//! The switcher of `switcher/selects_scene`, its scene switched every few
//! frames while the render size changes and the simulation restarts: a VJ set
//! of thousands of frames, in which nothing may pile up.

use crate::Result;
use crate::graph_tests::switcher::selects_scene;
use compiler::data_graph::ErasedDataNode;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    selects_scene::test()
}
