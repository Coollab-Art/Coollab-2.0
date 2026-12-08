//! What a shader's uniform field is declared as, from what it stores: its GLSL or WGSL type,
//! and the authoring data type of that ValueType. The field stores a 32-bit format, the user
//! wires a 64-bit value; narrowing between them happens in one place, the runtime's
//! `write_encoded_bytes`. A value of a ValueType no GLSL type holds (a date, an enum) is
//! converted to one before it (`convert_uniform_fields`). See
//! `162-Value Widths and Shader Types.md`, `118-UBO Field Type Checking.md` and
//! `248-Scenes Declare Slots.md`.

use runtime::gpu::shader_type::ShaderType;
use runtime::operations::prelude::DataType;
use slots::{CodeEncoding, Encoding, Form, LeafType, SlotType, Stored, ValueType};
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// Errors for data no uniform holds (a 64-bit format, a text).
pub(crate) fn glsl_type_of(stored: &Stored) -> Result<&'static str> {
    shader_type_of_stored(stored).map(ShaderType::glsl)
}

/// The WGSL type of a shader's value in `encoding`; errors for an encoding no WGSL value holds
/// (a text).
pub(crate) fn wgsl_type_of(encoding: &Encoding) -> Result<&'static str> {
    shader_type_of(encoding).map(ShaderType::wgsl)
}

/// The WGSL type of a value code holds in `encoding` ([`shader_type_of_code`]).
pub(crate) fn wgsl_type_of_code(encoding: &CodeEncoding) -> Result<&'static str> {
    shader_type_of_code(encoding).map(ShaderType::wgsl)
}

/// The shader type holding a value code holds in `encoding`: that of each encoding it may be at
/// runtime, which all agree, a colour's space being no part of its type.
pub(crate) fn shader_type_of_code(encoding: &CodeEncoding) -> Result<ShaderType> {
    let possible = encoding.possible_encodings();
    let mut types = possible.iter().map(shader_type_of);
    let first = types
        .next()
        .with_internal_context(|| format!("{encoding:?} may be in no encoding"))??;
    for other in types {
        if other? != first {
            return Err(internal_error!(
                "the encodings {encoding:?} may be in are held in different shader types"
            ));
        }
    }
    Ok(first)
}

/// The shader type holding a shader's value in `encoding` (`Stored::of_shader_encoding`); an
/// unsupported error where none does.
pub(crate) fn shader_type_of(encoding: &Encoding) -> Result<ShaderType> {
    shader_type_of_stored(&Stored::of_shader_encoding(*encoding)?)
}

/// The shader type holding data stored as `stored` ([`ShaderType::of_stored`]); an unsupported
/// error where none does.
pub(crate) fn shader_type_of_stored(stored: &Stored) -> Result<ShaderType> {
    ShaderType::of_stored(stored)
        .ok_or_else(|| unsupported_error!("no shader type holds {stored:?}"))
}

/// One value of the encoding's ValueType, a colour's with alpha where it stores
/// one.
pub(crate) fn authoring_data_type_of(encoding: Encoding) -> DataType {
    DataType::Slot(SlotType::Leaf(LeafType::holding(&encoding, Form::Value)))
}

/// The type of the value a field storing `encoding` takes, of `taken_value_type`
/// (`UboField::taken_value_type`).
pub(crate) fn value_type_of(taken_value_type: ValueType, encoding: Encoding) -> DataType {
    if taken_value_type == encoding.value_type() {
        authoring_data_type_of(encoding)
    } else {
        DataType::Slot(SlotType::single(taken_value_type))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::{AngleUnit, CoordinateFrame, DirectionRemap, Format};

    /// An angle in any unit is a `float`, a direction a vector, but a
    /// direction mapped into [0, 1] only an image stores.
    #[test]
    fn a_unit_or_a_frame_is_no_part_of_the_glsl_type() {
        let angle = Encoding::Angle {
            unit: AngleUnit::Degrees,
        };
        assert_eq!(
            glsl_type_of(&Stored::of_shader_encoding(angle).unwrap()).ok(),
            Some("float")
        );
        let direction = |remap| Encoding::Direction3D {
            frame: CoordinateFrame::Tangent,
            remap,
        };
        assert_eq!(
            wgsl_type_of(&direction(DirectionRemap::None)).ok(),
            Some("vec3<f32>")
        );
        assert!(wgsl_type_of(&direction(DirectionRemap::HalfOffset)).is_err());
    }

    #[test]
    fn no_uniform_holds_a_64_bit_format() {
        assert!(glsl_type_of(&Stored::NUMBER_F64).is_err());
        assert_eq!(glsl_type_of(&Stored::INTEGER_U32).ok(), Some("uint"));
        assert_eq!(glsl_type_of(&Stored::INTEGER_I32).ok(), Some("int"));
        assert!(
            glsl_type_of(&Stored::new(Encoding::Percentage, Format::UNORM16).unwrap()).is_err(),
            "a normalised format is an image's"
        );
    }
}
