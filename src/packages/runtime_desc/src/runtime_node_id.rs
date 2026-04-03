/// Index of a node within a RuntimeGraphDesc / RuntimeGraph.
/// Sequential, assigned by RuntimeGraphDesc::add_node().
/// NB: it's important that the nodes in the RuntimeGraph are added in the same order as the nodes in the RuntimeGraphDesc, so that the indices match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RuntimeNodeIndex(pub usize);
