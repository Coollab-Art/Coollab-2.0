use crate::uniform_field::glsl_type_of;
use slots::{Encoding, Role};
use utils::{OptionExt, Result, internal_error};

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
    /// What the field holds, as reflected from the shader's type (a `float`
    /// is a `Number`), unless the code declaring it says more
    /// (`UboLayout::declare_field`).
    pub encoding: Encoding,
    /// The role its value plays, which decides how an integer narrows into
    /// it (`Narrowing::for_role`).
    pub role: Option<Role>,
}

impl UboLayout {
    /// Declares that the field `name` holds `encoding`, which reflection
    /// cannot tell (a `float` holding a time in seconds), playing `role`.
    /// Errs when the shader stores the field as another GLSL type. See
    /// `250-Clock Roles.md`.
    pub fn declare_field(
        &mut self,
        name: &str,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        let field = self
            .fields
            .iter_mut()
            .find(|field| field.name == name)
            .with_internal_context(|| format!("the uniform block has no field '{name}'"))?;
        let (declared, stored) = (glsl_type_of(encoding)?, glsl_type_of(field.encoding)?);
        if declared != stored {
            return Err(internal_error!(
                "the field '{name}' is declared a {declared}, but the shader stores a {stored}"
            ));
        }
        field.encoding = encoding;
        field.role = role;
        Ok(())
    }
}
