use utils::Uuid;

// TODO make a macro to simplify the declaration of new ID types
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RuntimeNodeId(pub Uuid);

// TODO implement fmt::Display for all ID types?
impl RuntimeNodeId {
    #[allow(clippy::new_without_default)] // We want to be explicit when creating a UUID, as it can be "costly"
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
