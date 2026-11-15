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
    pub sampling: TextureSampling,
}

/// How a pass's shader samples a binding: what decides whether the image
/// bound there needs a mip chain (`place_mip_chains`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureSampling {
    /// Not a sampled texture.
    None,
    /// A texture read at level 0 only.
    LevelZero,
    /// A texture sampled at a level that may be above 0, through a sampler
    /// that lets it.
    AboveLevelZero,
}

pub(crate) fn binding_slot(
    name: impl Into<String>,
    location: BindingLocation,
    access: BindingAccess,
    sampling: TextureSampling,
    producer: impl IntoOutputPin,
) -> BindingSlot {
    let name = name.into();
    BindingSlot {
        resource: InputPin::new_connected(format!("binding.{name}"), producer),
        name,
        location,
        access,
        sampling,
    }
}
