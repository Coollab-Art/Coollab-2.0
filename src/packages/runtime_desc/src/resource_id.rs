/// Identifies a Resource within a RuntimeGraph (e.g. a PingPongTexture for a persistent ISF buffer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourceIndex(pub usize);
