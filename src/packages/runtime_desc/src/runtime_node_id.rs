/// Sequential, assigned by `RuntimeGraphDesc::add_node()`. Nodes in the
/// RuntimeGraph must be added in the same order as in the RuntimeGraphDesc, so
/// the indices match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RuntimeNodeIndex(pub usize);
