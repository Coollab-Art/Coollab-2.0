use std::marker::PhantomData;
pub use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Id<T>(pub Uuid, PhantomData<fn() -> T>); //  TODO remove this, create new-type structs when needed (cf RuntimeNodeId)

impl<T> Id<T> {
    #[allow(clippy::new_without_default)] // We want to be explicit when creating a UUID, as it can be "costly"
    pub fn new() -> Self {
        Id(Uuid::new_v4(), PhantomData)
    }
}

impl<T> std::ops::Deref for Id<T> {
    type Target = Uuid;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
