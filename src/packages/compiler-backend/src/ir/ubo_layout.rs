use runtime::operations::prelude::DataType;

/// The std140 byte layout of a uniform buffer, reflected off the consuming
/// shader's block declaration at graph-build time. Consumed at lowering (each
/// value pin resolves to its field's `offset`); the runtime only sees baked
/// offsets. See `110-Bind Groups from Shader Reflection.md`.
#[derive(Debug, Clone, PartialEq)]
pub struct UboLayoutDesc {
    /// Total buffer size in bytes. naga's struct span is the end of the last
    /// member, NOT rounded up to 16 (see the naga UBO `span` gotcha in
    /// `guidelines/3-glsl.md`).
    pub size: u32,
    pub fields: Vec<UboFieldDesc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UboFieldDesc {
    pub name: String,
    /// Byte offset inside the buffer.
    pub offset: u32,
    /// The field's GLSL representation type (reflected from the shader)
    pub data_type: DataType,
}
