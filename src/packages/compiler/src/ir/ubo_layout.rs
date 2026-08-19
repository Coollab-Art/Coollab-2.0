use runtime::operations::prelude::ShaderType;

/// The std140 byte layout of a uniform buffer, reflected off the consuming
/// shader's block declaration at graph-build time. Consumed at codegen (each
/// value pin resolves to its field's `offset`); the runtime only sees baked
/// offsets. See `110-Bind Groups from Shader Reflection.md`.
#[derive(Debug, Clone, PartialEq)]
pub struct UboLayout {
    /// Total buffer size in bytes. naga's struct span is the end of the last
    /// member, NOT rounded up to 16 (see the naga UBO `span` gotcha in
    /// `guidelines/glsl.md`).
    pub size: u32,
    pub fields: Vec<UboField>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UboField {
    pub name: String,
    /// Byte offset inside the buffer.
    pub offset: u32,
    /// The type the shader declared this field as (reflected from it).
    pub shader_type: ShaderType,
}
