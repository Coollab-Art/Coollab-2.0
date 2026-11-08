use crate::pin::{InputPin, IntoOutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;

/// One resource a pass binds. The pin takes any producer; codegen checks its
/// data type, and how the shader accesses it, against the binding the
/// pipeline's layout declares there.
#[derive(Debug, Clone)]
pub struct BindingSlot {
    /// The shader's name for the binding. Its pin is named `binding.<name>`,
    /// so a binding never shadows one of the pass's own pins.
    pub name: String,
    pub location: BindingLocation,
    pub access: BindingAccess,
    pub resource: InputPin<TypedAtConstruction>,
}

pub(crate) fn binding_slot(
    name: impl Into<String>,
    location: BindingLocation,
    access: BindingAccess,
    producer: impl IntoOutputPin,
) -> BindingSlot {
    let name = name.into();
    BindingSlot {
        resource: InputPin::new_connected(format!("binding.{name}"), producer),
        name,
        location,
        access,
    }
}
