//! What a particle attribute is on the GPU: the encoding each canonical role is stored in, in each
//! dimension, its default, and which Table columns can play it, written once for every reader.

use crate::shader_interface::encoding_of_value_type;
use naga::TypeInner;
use slots::{
    Domain, ElementRole, Encoding, FloatWidth, IntWidth, Member, OutputContent, OutputSlotContract,
    Produces, SimpleType, SlotId, Table,
};
use utils::{Result, unsupported_error, user_error};

/// The space a particle system lives in. Rules are written against the aliases `Vec` and
/// `Rotation`, which each dimension binds.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    Two,
    Three,
}

impl Dimension {
    /// The WGSL declaring `Vec` and `Rotation` (an angle in 2D, a quaternion in 3D).
    pub fn aliases_wgsl(self) -> &'static str {
        match self {
            Dimension::Two => {
                r"alias Vec = vec2<f32>;
alias Rotation = f32;
"
            }
            Dimension::Three => {
                r"alias Vec = vec3<f32>;
alias Rotation = vec4<f32>;
"
            }
        }
    }

    fn vec_encoding(self) -> Encoding {
        match self {
            Dimension::Two => Encoding::Vector2(FloatWidth::F32),
            Dimension::Three => Encoding::Vector3(FloatWidth::F32),
        }
    }

    fn rotation_encoding(self) -> Encoding {
        match self {
            Dimension::Two => Encoding::Number(FloatWidth::F32),
            Dimension::Three => Encoding::Vector4(FloatWidth::F32),
        }
    }
}

/// One `T` per dimension.
#[derive(Clone, PartialEq, Debug)]
pub struct PerDimension<T> {
    pub two: T,
    pub three: T,
}

impl<T> PerDimension<T> {
    /// The `T` of each dimension, as `of` gives it.
    pub fn new(mut of: impl FnMut(Dimension) -> T) -> Self {
        Self {
            two: of(Dimension::Two),
            three: of(Dimension::Three),
        }
    }

    /// The same `T` in each dimension.
    pub fn same(value: T) -> Self
    where
        T: Clone,
    {
        Self::new(|_| value.clone())
    }

    pub fn get(&self, dimension: Dimension) -> &T {
        match dimension {
            Dimension::Two => &self.two,
            Dimension::Three => &self.three,
        }
    }
}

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

/// The encoding `role` is stored in, in `dimension`.
pub fn role_encoding(role: ElementRole, dimension: Dimension) -> Encoding {
    match role {
        ElementRole::Position | ElementRole::Velocity | ElementRole::Scale => {
            dimension.vec_encoding()
        }
        ElementRole::Rotation => dimension.rotation_encoding(),
        // TODO(Particles) in the GPU colour encoding of the colour model, once a rule reads one.
        // Until the colour role has a colour space, its components are taken as linear: an
        // authored sRGB colour shows brighter than written, accepted until then.
        ElementRole::Color => Encoding::Vector4(FloatWidth::F32),
        ElementRole::Opacity | ElementRole::Age | ElementRole::Lifetime | ElementRole::Radius => {
            Encoding::Number(FloatWidth::F32)
        }
        ElementRole::Size => Encoding::Vector2(FloatWidth::F32),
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
        ElementRole::Scale
        | ElementRole::Opacity
        | ElementRole::Radius
        | ElementRole::Size
        | ElementRole::Color => format!("{ty}(1.0)"),
        ElementRole::Rotation => match dimension {
            Dimension::Two => format!("{ty}()"),
            // The identity quaternion: no axis, a real part of 1.
            Dimension::Three => format!("{ty}(0.0, 0.0, 0.0, 1.0)"),
        },
        // `bitcast` of +inf: WGSL has no infinite literal.
        ElementRole::Lifetime => format!("bitcast<{ty}>(0x7f800000u)"),
    })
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

/// The contract of a column of a particle Table, `produces` as it says: never negative when it
/// is stored unsigned (an `element_id`), which an unsigned encoding declares.
pub(super) fn column_contract(
    id: SlotId,
    slot_type: SimpleType,
    produces: Produces,
) -> OutputSlotContract {
    let unsigned = matches!(produces, Produces::Fixed(encoding) if encoding.is_unsigned());
    let mut contract = OutputSlotContract::new(id, slot_type, produces);
    if let (true, OutputContent::Simple(simple)) = (unsigned, &mut contract.content) {
        simple.domain = Some(Domain::NON_NEGATIVE);
    }
    contract
}
