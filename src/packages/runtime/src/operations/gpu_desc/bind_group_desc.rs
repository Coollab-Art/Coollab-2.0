use crate::operations::prelude::*;

/// The shader-side name was resolved to `binding` at graph build; the runtime
/// binds positionally, no name matching. See `114-Positional Runtime Bind Groups.md`.
#[derive(Debug, Clone)]
pub struct BindGroupEntryDesc {
    pub binding: u32,
    pub resource: BindingResourceDesc,
}

/// The source of the concrete GPU object a binding needs. Every resource flows
/// through a pin - a sampler's config is an `InterpolationFilter` enum value,
/// fed by a constant (or any future producer).
#[derive(Debug, Clone)]
pub enum BindingResourceDesc {
    UniformBuffer(InputPin<dtype::UniformBuffer>),
    Texture(InputPin<dtype::Image>),
    Sampler(InputPin<dtype::Enum<InterpolationFilter>>),
}
