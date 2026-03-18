use utils::Uuid;

/// Identifies a Resource within a RuntimeGraph (e.g. a PingPongTexture for a persistent ISF buffer).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourceId(pub Uuid);

impl ResourceId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
