use crate::pin::{InputPin, TypedAtConstruction};
use crate::uniform_field::{authoring_data_type_of, glsl_type_of, value_type_of};
use runtime::operations::prelude::{DataType, is_convertible};
use slots::{AcceptedEncodings, Encoding, Role, SlotType, Stored, ValueType};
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
    /// The ValueType its pin takes. Another ValueType than `stored`'s where
    /// a shader has no type for it (a date in a `vec4`, an enum in an `int`):
    /// `convert_uniform_fields` then inserts the conversion to `stored`'s
    /// ValueType before codegen.
    pub taken_value_type: ValueType,
    /// What the field stores, as reflected from the shader's type (a `float`
    /// is a `Number` in `f32`), its encoding unless the code declaring it says
    /// more (`UboLayout::declare_field`).
    pub stored: Stored,
    /// The role its value plays, which decides how an integer narrows into
    /// it (`Narrowing::for_role`).
    pub role: Option<Role>,
}

impl UboField {
    /// The type of the value its pin takes.
    pub(crate) fn value_type(&self) -> DataType {
        value_type_of(self.taken_value_type, self.stored.encoding())
    }

    /// A fresh pin of the value it takes: a CPU value, in the encoding a
    /// value holds, which the uniform write converts into its own
    /// (`write_encoded_bytes`).
    pub(crate) fn value_pin(&self) -> InputPin<TypedAtConstruction> {
        InputPin::new_typed(self.name.clone(), self.value_type())
            .with_part_accepts(AcceptedEncodings::of_cpu_value(self.taken_value_type))
    }
}

impl UboLayout {
    /// Declares that the field `name` takes a `taken_value_type` stored as
    /// `encoding`, which reflection cannot tell (a `float` holding a time in
    /// seconds, a `vec4` holding a date), playing `role`. Errs when the
    /// shader stores the field as another GLSL type, or in a format `encoding`
    /// doesn't admit, or when no conversion turns a `taken_value_type` into
    /// what `encoding` stores. See `250-Clock Roles.md`.
    pub fn declare_field(
        &mut self,
        name: &str,
        taken_value_type: ValueType,
        encoding: Encoding,
        role: Option<Role>,
    ) -> Result<()> {
        let field = self
            .fields
            .iter_mut()
            .find(|field| field.name == name)
            .with_internal_context(|| format!("the uniform block has no field '{name}'"))?;
        let declared_stored = field.stored.with_encoding(encoding)?;
        let (declared, stored) = (
            glsl_type_of(&declared_stored)?,
            glsl_type_of(&field.stored)?,
        );
        if declared != stored {
            return Err(internal_error!(
                "the field '{name}' is declared a {declared}, but the shader stores a {stored}"
            ));
        }
        let value_type = DataType::Slot(SlotType::single(taken_value_type));
        if taken_value_type != encoding.value_type()
            && !is_convertible(&value_type, &authoring_data_type_of(encoding))
        {
            return Err(internal_error!(
                "the field '{name}' takes a {taken_value_type:?}, which converts to no {:?} for its {declared}",
                encoding.value_type()
            ));
        }
        field.taken_value_type = taken_value_type;
        field.stored = declared_stored;
        field.role = role;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_of_a_vec4() -> UboLayout {
        let stored = Stored::VECTOR4_F32;
        UboLayout {
            size: 16,
            fields: vec![UboField {
                name: "a".to_owned(),
                offset: 0,
                taken_value_type: stored.value_type(),
                stored,
                role: None,
            }],
        }
    }

    /// A date has no shader type: a `vec4` stores it, converted to one.
    #[test]
    fn a_field_takes_a_kind_its_shader_type_stores_once_converted() {
        let mut layout = layout_of_a_vec4();
        layout
            .declare_field(
                "a",
                ValueType::Date,
                Encoding::Vector4,
                None,
            )
            .unwrap();
        assert_eq!(layout.fields[0].value_type(), DataType::DATE);
    }

    #[test]
    fn a_field_refuses_a_kind_nothing_converts() {
        let mut layout = layout_of_a_vec4();
        assert!(
            layout
                .declare_field(
                    "a",
                    ValueType::Path,
                    Encoding::Vector4,
                    None
                )
                .is_err()
        );
        assert!(
            layout
                .declare_field(
                    "a",
                    ValueType::Integer,
                    Encoding::Integer,
                    None
                )
                .is_err(),
            "an int is not a vec4"
        );
    }
}
