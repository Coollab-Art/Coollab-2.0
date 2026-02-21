use utils::Uuid;

// TODO make a macro to simplify the declaration of new ID types
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RuntimeNodeId(pub Uuid);

impl RuntimeNodeId {
    #[allow(clippy::new_without_default)] // We want to be explicit when creating a UUID, as it can be "costly"
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
