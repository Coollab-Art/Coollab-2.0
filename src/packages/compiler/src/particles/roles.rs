//! What a particle attribute is on the GPU: the encoding each canonical role is stored in, in each
//! dimension, its default, and which Table columns can play it, written once for every reader.

use super::Dimension;
use crate::shader_interface::encoding_of_value_type;
use naga::TypeInner;
use slots::{ElementRole, Encoding, FloatWidth, IntWidth, Member, SimpleType, Table};
use utils::{Result, unsupported_error, user_error};

/// The encoding a field of type `inner` stores, if an attribute may have it: what a GPU buffer
/// holds per particle and a Table column gives back - an `f32`, an `i32`, a `u32` or a vector of
/// `f32`.
pub fn attribute_encoding_of(inner: &TypeInner) -> Option<Encoding> {
    let encoding = encoding_of_value_type(inner)?;
    attribute_wgsl_type(encoding).is_ok().then_some(encoding)
}

/// How WGSL writes a value of an attribute encoding.
pub fn attribute_wgsl_type(encoding: Encoding) -> Result<&'static str> {
    Ok(match encoding {
        Encoding::Number(FloatWidth::F32) => "f32",
        Encoding::Integer(IntWidth::I32) => "i32",
        Encoding::Integer(IntWidth::U32) => "u32",
        Encoding::Vector2(FloatWidth::F32) => "vec2<f32>",
        Encoding::Vector3(FloatWidth::F32) => "vec3<f32>",
        Encoding::Vector4(FloatWidth::F32) => "vec4<f32>",
        other => {
            return Err(unsupported_error!(
                "a particle attribute stored as {other:?}"
            ));
        }
    })
}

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

/// The encoding `role` is stored in, in `dimension`.
pub fn role_encoding(role: ElementRole, dimension: Dimension) -> Encoding {
    match role {
        ElementRole::Position | ElementRole::Velocity | ElementRole::Size => {
            dimension.vec_encoding()
        }
        ElementRole::Rotation => dimension.rotation_encoding(),
        // TODO(Particles) in the GPU colour encoding of the colour model, once a rule reads one.
        // Until the colour role has a colour space, its components are taken as linear: an
        // authored sRGB colour shows brighter than written, accepted until then.
        ElementRole::Color => Encoding::Vector4(FloatWidth::F32),
        ElementRole::Opacity | ElementRole::Age | ElementRole::Lifetime => {
            Encoding::Number(FloatWidth::F32)
        }
        ElementRole::Id => Encoding::Integer(IntWidth::U32),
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
        // What it is computed as, of what its two parts are when nothing writes them.
        ElementRole::Size => format!(
            "({} * {})",
            base_size_default_wgsl(dimension)?,
            scale_default_wgsl(dimension)?
        ),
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

/// The size a particle is born with when nothing writes its `base_size`, as WGSL of a `Vec`: a
/// fiftieth of the image's height, the image being 2 units tall - a few hundred particles read as
/// dots apart, none hiding the image, from the first particle a spawner throws.
pub fn base_size_default_wgsl(dimension: Dimension) -> Result<String> {
    Ok(format!(
        "{}(0.04)",
        attribute_wgsl_type(dimension.vec_encoding())?
    ))
}

/// The multiplier of a particle's `base_size` when nothing writes its `scale`, as WGSL of a `Vec`:
/// none.
pub fn scale_default_wgsl(dimension: Dimension) -> Result<String> {
    Ok(format!(
        "{}(1.0)",
        attribute_wgsl_type(dimension.vec_encoding())?
    ))
}

/// The column of `table` playing `role`, if any. A user error when it holds something else than
/// what the role is stored as in `dimension`.
pub(super) fn column_playing(
    table: &Table,
    role: ElementRole,
    dimension: Dimension,
) -> Result<Option<&Member>> {
    let Some(column) = table.column_with_role(role) else {
        return Ok(None);
    };
    let wanted = role_encoding(role, dimension).kind();
    if column.slot_type.column_type().map(SimpleType::kind) != Some(&wanted) {
        return Err(user_error!(
            "the column `{}` plays the {} role, but holds {}",
            column.id,
            role.slot_id(),
            column.slot_type
        )
        .fix(format!("give it a column of {}", wanted.label())));
    }
    Ok(Some(column))
}
