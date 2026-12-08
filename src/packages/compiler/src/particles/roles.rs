//! What a particle attribute is on the GPU: the encoding each canonical role is stored in, in each
//! dimension, its default, and which Table columns can play it, written once for every reader.

use super::{Derived, Dimension};
use crate::shader_interface::shader_type_of_type;
use crate::uniform_field::shader_type_of_stored;
use naga::TypeInner;
use runtime::gpu::shader_type::ShaderType;
use slots::ValueTypeFamily;
use slots::{
    AlphaEncoding, DeclaredEncoding, Domain, ElementRole, Encoding, Form, Format, LeafType, Member,
    Stored, Table, TimeEncodingUnit, ValueType,
};
use strum::IntoEnumIterator;
use utils::{Result, ResultExt, unsupported_error, user_error};

/// The shader type of a field of type `inner`, if an attribute may have it: what a GPU buffer
/// holds per particle and a Table column gives back - an `f32`, an `i32`, a `u32` or a vector of
/// `f32` - whatever its numbers mean.
pub fn attribute_shader_type_of(inner: &TypeInner) -> Option<ShaderType> {
    let shader_type = shader_type_of_type(inner)?;
    attribute_wgsl_of_shader_type(shader_type)
        .is_ok()
        .then_some(shader_type)
}

/// What a particle attribute of `encoding` is stored as on the GPU: in 32 bits, as a shader holds
/// its ValueType, but for its integers, unsigned: the integer attributes are ids, indices of a
/// source and of an enum's option, none negative.
// TODO(Particles) an attribute of integers that may be negative (a Table's column copied at
// birth) stored as `i32`, from the domain its declaration states.
pub fn attribute_stored(encoding: Encoding) -> Result<Stored> {
    match encoding.value_type() {
        ValueType::Integer => Stored::new(encoding, Format::U32),
        _ => Stored::of_shader_encoding(encoding),
    }
    .with_internal_context(|| {
        format!("a particle attribute stored as {encoding:?}, which no shader value holds")
    })
}

/// The values a particle attribute of `encoding` holds, where they are narrower than its
/// ValueType's: its integers never negative ([`attribute_stored`]).
pub fn attribute_domain(encoding: Encoding) -> Option<Domain> {
    (encoding.value_type() == ValueType::Integer).then_some(Domain::NON_NEGATIVE)
}

/// The shader type holding a particle attribute of `encoding` ([`attribute_stored`]).
pub fn attribute_shader_type(encoding: Encoding) -> Result<ShaderType> {
    shader_type_of_stored(&attribute_stored(encoding)?)
}

/// How WGSL writes a value of an attribute encoding: the type holding it, whatever its numbers
/// mean (a colour a `vec4<f32>`, a rotation an `f32`).
pub fn attribute_wgsl_type(encoding: Encoding) -> Result<&'static str> {
    attribute_wgsl_of_shader_type(attribute_shader_type(encoding)?)
}

/// How WGSL writes an attribute of `shader_type`; an unsupported error for a type no attribute
/// has.
fn attribute_wgsl_of_shader_type(shader_type: ShaderType) -> Result<&'static str> {
    let unsupported = || unsupported_error!("a particle attribute of {shader_type:?}");
    match shader_type {
        ShaderType::F32
        | ShaderType::I32
        | ShaderType::U32
        | ShaderType::Vec2F32
        | ShaderType::Vec3F32
        | ShaderType::Vec4F32 => Ok(shader_type.wgsl()),
        ShaderType::Vec2I32
        | ShaderType::Vec3I32
        | ShaderType::Vec4I32
        | ShaderType::Vec2U32
        | ShaderType::Vec3U32
        | ShaderType::Vec4U32
        | ShaderType::Mat3F32
        | ShaderType::Mat4F32 => Err(unsupported()),
    }
}

/// A particle's colour as its system stores it: in linear light, where colours blend and add up,
/// its alpha straight, overshooting 1 to hold light brighter than white.
pub const PARTICLE_COLOR_ENCODING: Encoding = Encoding::linear_color(AlphaEncoding::Straight);

/// Where a particle born of a row of a Table takes an attribute from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AtBirth {
    /// The row's column playing it, when its Table has one: its starting value.
    FromItsRow,
    /// Its pool, whatever its row says: a newborn is of age 0, of an id its pool hands out, of
    /// the source its pool knows it by - so another system's deaths Table, whose rows carry
    /// their dead particles' ids and ages, spawns fresh particles
    /// (`283-Spawn from Table and Deaths Table.md`).
    FromItsPool,
}

/// Where a particle born of a row of a Table takes `role` from.
pub fn role_at_birth(role: ElementRole) -> AtBirth {
    match role {
        ElementRole::Position
        | ElementRole::Rotation
        | ElementRole::Color
        | ElementRole::Velocity
        | ElementRole::Lifetime
        | ElementRole::Size
        | ElementRole::Opacity => AtBirth::FromItsRow,
        ElementRole::Id | ElementRole::Age => AtBirth::FromItsPool,
    }
}

/// The encoding `role` is stored in, in `dimension`: the system's, never its first writer's,
/// each rule converting into the one it declares (`305-Every Encoding Declared.md`).
pub fn role_encoding(role: ElementRole, dimension: Dimension) -> Encoding {
    match role {
        ElementRole::Position | ElementRole::Velocity | ElementRole::Size => {
            ValueTypeFamily::Vector.shader_encoding(dimension)
        }
        ElementRole::Rotation => ValueTypeFamily::Rotation.shader_encoding(dimension),
        ElementRole::Color => PARTICLE_COLOR_ENCODING,
        ElementRole::Opacity => Encoding::Opacity,
        ElementRole::Age | ElementRole::Lifetime => Encoding::Duration {
            unit: TimeEncodingUnit::Seconds,
        },
        ElementRole::Id => Encoding::Integer,
    }
}

/// The encoding a shader reads a column of `value_type` playing `role` in, in `dimension`: the
/// role's own, for a column of its ValueType - converted into its storage where it is bound - or a
/// Number's, for a column of numbers playing a role a number stands for, as the role holds it (an
/// opacity, an age or a lifetime in seconds, a 2D rotation in radians): what a CSV's column of
/// them is. `None` for a column that cannot play it.
pub(super) fn column_read_encoding(
    value_type: ValueType,
    role: ElementRole,
    dimension: Dimension,
) -> Option<Encoding> {
    read_encoding_of_column(value_type, role_encoding(role, dimension))
}

/// Whether a column of `value_type` can play `role` in a dimension ([`column_read_encoding`]):
/// what a user is offered to set it to.
pub fn column_can_play(value_type: ValueType, role: ElementRole) -> bool {
    Dimension::iter().any(|dimension| column_read_encoding(value_type, role, dimension).is_some())
}

/// The encoding a shader reads a column of `value_type` standing for elements of `element` in:
/// `element`, for a column of its ValueType - converted into it where it is bound - or a Number's,
/// for a column of numbers standing for what a number is as it is
/// (`Encoding::holds_plain_numbers`). `None` for a column that cannot stand for it.
pub(super) fn read_encoding_of_column(
    value_type: ValueType,
    element: Encoding,
) -> Option<Encoding> {
    if value_type == element.value_type() {
        return Some(element);
    }
    (value_type == ValueType::Number && element.holds_plain_numbers()).then_some(Encoding::Number)
}

/// The encoding the code of a parameter or a member playing `role` reads or writes it in, in
/// `dimension`, `declared` beside it: the one it declares where the role's type has a choice -
/// `color`'s space and alpha, a 2D `rotation`'s unit - else the role's storage. A user error where
/// a choice is undeclared. A 3D `rotation`, a quaternion, has no unit: its 2D unit declared is
/// ignored.
pub fn role_code_encoding(
    role: ElementRole,
    dimension: Dimension,
    declared: &DeclaredEncoding,
) -> Result<Encoding> {
    let stored = role_encoding(role, dimension);
    if (role, dimension) == (ElementRole::Rotation, Dimension::Three) {
        return Ok(stored);
    }
    let slot_type = LeafType::holding(&stored, Form::Value);
    match declared.chosen_shader_encoding(&slot_type) {
        Ok(view) => Ok(view.unwrap_or(stored)),
        Err(_) if *declared == DeclaredEncoding::default() => {
            let example = match role {
                ElementRole::Color => "a space and an alpha, LinearSrgb and Straight for instance",
                _ => "a unit, Radians for instance",
            };
            Err(user_error!(
                "no encoding is declared to read or write `{}` in, a {}",
                role.slot_id(),
                stored.value_type().label()
            )
            .fix(format!("declare it beside its role: {example}")))
        }
        Err(error) => Err(error.context(format!("in `{}`", role.slot_id()))),
    }
}

/// The encoding of the `force` a rule's `force` stage writes, summed over the rules: a vector of
/// the dimension (`Displacement` in a rule's code).
pub fn force_encoding(dimension: Dimension) -> Encoding {
    ValueTypeFamily::Vector.shader_encoding(dimension)
}

/// The value a particle has for `role` when nothing writes it, as WGSL of [`role_encoding`]'s
/// type: white, at the origin, living forever, etc.
pub fn role_default_wgsl(role: ElementRole, dimension: Dimension) -> Result<String> {
    let ty = attribute_wgsl_type(role_encoding(role, dimension))?;
    Ok(match role {
        ElementRole::Position | ElementRole::Velocity | ElementRole::Age | ElementRole::Id => {
            format!("{ty}()")
        }
        ElementRole::Opacity | ElementRole::Color => format!("{ty}(1.0)"),
        // A Table's column of it: what a particle's `size` is when nothing writes its parts.
        ElementRole::Size => Derived::Size.default_wgsl(dimension)?,
        ElementRole::Rotation => match dimension {
            Dimension::Two => format!("{ty}()"),
            // The identity quaternion: no axis, a real part of 1.
            Dimension::Three => format!("{ty}(0.0, 0.0, 0.0, 1.0)"),
        },
        // A pool's particles die of age (`ParticleSystemPlan::dies_of_age`): long enough to see
        // one cross the image, short enough that a spawner left alone does not fill its pool.
        ElementRole::Lifetime => format!("{ty}(5.0)"),
    })
}

/// The column of `table` playing `role`, if any, and the encoding a shader reads it in
/// ([`column_read_encoding`]). A user error when it holds what cannot play the role in
/// `dimension`.
pub(super) fn column_playing(
    table: &Table,
    role: ElementRole,
    dimension: Dimension,
) -> Result<Option<(&Member, Encoding)>> {
    let Some(column) = table.column_with_role(role) else {
        return Ok(None);
    };
    let read_as = (column.slot_type.column_type())
        .and_then(|column_type| column_read_encoding(*column_type.value_type(), role, dimension));
    let Some(read_as) = read_as else {
        return Err(user_error!(
            "the column `{}` plays the {} role, but holds {}",
            column.id,
            role.slot_id(),
            column.slot_type
        )
        .fix(format!(
            "give it a column of {}",
            role_encoding(role, dimension).value_type().label()
        )));
    };
    Ok(Some((column, read_as)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A role is stored as what it means, never as bare numbers: its ValueType, in each dimension,
    /// and a shader type holding it.
    #[test]
    fn every_role_is_stored_in_an_encoding_a_shader_holds() {
        for dimension in Dimension::iter() {
            for role in ElementRole::iter() {
                let encoding = role_encoding(role, dimension);
                assert!(
                    attribute_wgsl_type(encoding).is_ok(),
                    "{role:?} in {dimension:?}"
                );
            }
        }
    }

    /// A Table's colours play `color` as they are, and its numbers an opacity, but not a colour.
    #[test]
    fn a_column_plays_a_role_of_its_kind_or_a_number_one() {
        let two = Dimension::Two;
        assert_eq!(
            column_read_encoding(ValueType::Color, ElementRole::Color, two),
            Some(PARTICLE_COLOR_ENCODING)
        );
        assert_eq!(
            column_read_encoding(ValueType::Number, ElementRole::Opacity, two),
            Some(Encoding::Number)
        );
        assert_eq!(
            column_read_encoding(ValueType::Vector4, ElementRole::Color, two),
            None
        );
        assert_eq!(
            column_read_encoding(ValueType::Number, ElementRole::Color, two),
            None
        );
    }

    /// A column is offered a role it plays in one dimension at least: a Vector2 a position (in
    /// 2D), a Vector3 too (in 3D), a word none.
    #[test]
    fn a_column_can_play_a_role_it_plays_in_either_dimension() {
        assert!(column_can_play(ValueType::Vector2, ElementRole::Position));
        assert!(column_can_play(ValueType::Vector3, ElementRole::Position));
        assert!(!column_can_play(ValueType::Vector4, ElementRole::Position));
        assert!(!column_can_play(ValueType::Color, ElementRole::Opacity));
        assert!(!ElementRole::iter().any(|role| column_can_play(ValueType::Text, role)));
    }
}
