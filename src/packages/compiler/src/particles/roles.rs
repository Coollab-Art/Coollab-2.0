//! What a particle attribute is on the GPU: the encoding each canonical role is stored in, in each
//! dimension, its default, and which Table columns can play it, written once for every reader.

use super::bindings::is_a_number;
use super::{DeclaredAttribute, Derived, Dimension};
use crate::shader_interface::encoding_of_value_type;
use naga::TypeInner;
use runtime::gpu::shader_type::ShaderType;
use slots::{
    AlphaEncoding, ColorRange, ColorSpace, ColorStorage, ElementRole, Encoding, FloatWidth,
    IntWidth, Member, NormalizedWidth, SimpleType, Table, TimeEncoding, TypeKind,
};
use utils::{Result, unsupported_error, user_error};

/// The encoding a field of type `inner` stores, if an attribute may have it: what a GPU buffer
/// holds per particle and a Table column gives back - an `f32`, an `i32`, a `u32` or a vector of
/// `f32` - as its type says it, without what its numbers mean (`shader_layout_of`).
pub fn attribute_encoding_of(inner: &TypeInner) -> Option<Encoding> {
    let encoding = encoding_of_value_type(inner)?;
    attribute_wgsl_type(encoding).is_ok().then_some(encoding)
}

/// How WGSL writes a value of an attribute encoding: the type holding it, whatever its numbers
/// mean (a colour a `vec4<f32>`, a rotation an `f32`).
pub fn attribute_wgsl_type(encoding: Encoding) -> Result<&'static str> {
    let unsupported = || unsupported_error!("a particle attribute stored as {encoding:?}");
    let shader_type = ShaderType::of(&encoding).ok_or_else(unsupported)?;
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
pub const STORED_COLOR: Encoding = Encoding::Color {
    storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
    space: ColorSpace::LinearSrgb,
    alpha: AlphaEncoding::Straight,
};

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
            dimension.vec_encoding()
        }
        ElementRole::Rotation => dimension.rotation_encoding(),
        ElementRole::Color => STORED_COLOR,
        ElementRole::Opacity => Encoding::Normalized(NormalizedWidth::F32),
        ElementRole::Age | ElementRole::Lifetime => {
            Encoding::Duration(TimeEncoding::Seconds(FloatWidth::F32))
        }
        ElementRole::Id => Encoding::Integer(IntWidth::U32),
    }
}

/// The encoding a shader reads a column of `kind` playing `role` in, in `dimension`: the role's
/// own, for a column of its kind - converted into its storage where it is bound - or a Number's,
/// for a column of numbers playing a role a number stands for, as the role holds it (an opacity,
/// an age or a lifetime in seconds, a 2D rotation in radians): what a CSV's column of them is.
/// `None` for a column that cannot play it.
pub(super) fn column_read_encoding(
    kind: TypeKind,
    role: ElementRole,
    dimension: Dimension,
) -> Option<Encoding> {
    let stored = role_encoding(role, dimension);
    if kind == stored.kind() {
        return Some(stored);
    }
    (kind == TypeKind::Number && is_a_number(&stored)).then_some(Encoding::Number(FloatWidth::F32))
}

/// The encoding a rule declaring `declared` reads and writes `role` in, in `dimension`: the one it
/// declares, for a role whose encoding has a choice beyond its WGSL type - `color`'s space and
/// alpha, a 2D `rotation`'s unit - which it must; else the role's storage, which it may not
/// declare otherwise. A 3D `rotation` is a quaternion, of no unit: what a rule declares of it is
/// its 2D one's.
pub fn role_view(
    role: ElementRole,
    dimension: Dimension,
    declared: &[DeclaredAttribute],
) -> Result<Encoding> {
    let stored = role_encoding(role, dimension);
    let declaration = (declared.iter()).find(|attribute| attribute.role() == Some(role));
    if (role, dimension) == (ElementRole::Rotation, Dimension::Three) {
        return Ok(stored);
    }
    let slot_type = if stored.has_alpha() {
        SimpleType::single(stored.kind()).with_alpha()
    } else {
        SimpleType::single(stored.kind())
    };
    let parts = declaration
        .map(DeclaredAttribute::declared_encoding)
        .unwrap_or_default();
    match (parts.shader_encoding(&slot_type), declaration) {
        (Ok(view), _) => Ok(view.unwrap_or(stored)),
        (Err(_), None) => {
            let example = match role {
                ElementRole::Color => r#"{id: "color", space: "LinearSrgb", alpha: "Straight"}"#,
                _ => r#"{id: "rotation", unit: "Radians"}"#,
            };
            Err(user_error!(
                "the rule declares no encoding it reads and writes `{}` in, a {}",
                role.slot_id(),
                stored.kind().label()
            )
            .fix(format!("declare it in its `attributes`: {example}")))
        }
        (Err(error), Some(_)) => {
            Err(error.context(format!("in the attribute `{}`", role.slot_id())))
        }
    }
}

/// The encoding of the `force` a rule's `force` stage writes: a `Vec`, summed over the rules.
pub fn force_encoding(dimension: Dimension) -> Encoding {
    dimension.vec_encoding()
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
        .and_then(|column_type| column_read_encoding(*column_type.kind(), role, dimension));
    let Some(read_as) = read_as else {
        return Err(user_error!(
            "the column `{}` plays the {} role, but holds {}",
            column.id,
            role.slot_id(),
            column.slot_type
        )
        .fix(format!(
            "give it a column of {}",
            role_encoding(role, dimension).kind().label()
        )));
    };
    Ok(Some((column, read_as)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::IntoEnumIterator;

    /// A role is stored as what it means, never as bare numbers: its kind, in each dimension,
    /// and a shader type holding it.
    #[test]
    fn every_role_is_stored_in_an_encoding_of_its_kind() {
        for dimension in Dimension::iter() {
            for role in ElementRole::iter() {
                let kind = match (role, dimension) {
                    (ElementRole::Position | ElementRole::Velocity | ElementRole::Size, _) => {
                        dimension.vec_encoding().kind()
                    }
                    (ElementRole::Rotation, Dimension::Two) => TypeKind::Rotation2D,
                    // A quaternion.
                    (ElementRole::Rotation, Dimension::Three) => TypeKind::Vector4,
                    (ElementRole::Color, _) => TypeKind::Color,
                    (ElementRole::Opacity, _) => TypeKind::Normalized,
                    (ElementRole::Age | ElementRole::Lifetime, _) => TypeKind::Duration,
                    (ElementRole::Id, _) => TypeKind::Integer,
                };
                let encoding = role_encoding(role, dimension);
                assert_eq!(encoding.kind(), kind, "{role:?} in {dimension:?}");
                assert!(attribute_wgsl_type(encoding).is_ok(), "{role:?}");
            }
        }
    }

    /// A Table's colours play `color` as they are, and its numbers an opacity, but not a colour.
    #[test]
    fn a_column_plays_a_role_of_its_kind_or_a_number_one() {
        let two = Dimension::Two;
        assert_eq!(
            column_read_encoding(TypeKind::Color, ElementRole::Color, two),
            Some(STORED_COLOR)
        );
        assert_eq!(
            column_read_encoding(TypeKind::Number, ElementRole::Opacity, two),
            Some(Encoding::Number(FloatWidth::F32))
        );
        assert_eq!(
            column_read_encoding(TypeKind::Vector4, ElementRole::Color, two),
            None
        );
        assert_eq!(
            column_read_encoding(TypeKind::Number, ElementRole::Color, two),
            None
        );
    }
}
