//! What a particle attribute is on the GPU: the type each canonical role has in each dimension,
//! and its default, written once for every reader.

use naga::{Scalar, ScalarKind, TypeInner, VectorSize};
use slots::ElementRole;

/// The space a particle system lives in. Rules are written against the aliases `Vec` and
/// `Rotation`, which each dimension binds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Dimension {
    Two,
    Three,
}

impl Dimension {
    pub const ALL: [Dimension; 2] = [Dimension::Two, Dimension::Three];

    /// The WGSL declaring `Vec` and `Rotation` (an angle in 2D, a quaternion in 3D).
    pub fn aliases_wgsl(self) -> &'static str {
        match self {
            Dimension::Two => "alias Vec = vec2<f32>;\nalias Rotation = f32;\n",
            Dimension::Three => "alias Vec = vec3<f32>;\nalias Rotation = vec4<f32>;\n",
        }
    }

    fn vec(self) -> AttributeType {
        match self {
            Dimension::Two => AttributeType::Vec2F32,
            Dimension::Three => AttributeType::Vec3F32,
        }
    }

    fn rotation(self) -> AttributeType {
        match self {
            Dimension::Two => AttributeType::F32,
            Dimension::Three => AttributeType::Vec4F32,
        }
    }
}

/// The types a particle attribute may have: what a GPU buffer stores per particle and a Table
/// column gives back.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AttributeType {
    F32,
    I32,
    U32,
    Vec2F32,
    Vec3F32,
    Vec4F32,
}

impl AttributeType {
    /// `None` for a type no attribute may have (a `bool`, a matrix, a struct).
    pub fn of(inner: &TypeInner) -> Option<Self> {
        match inner {
            TypeInner::Scalar(scalar) => match *scalar {
                Scalar::F32 => Some(AttributeType::F32),
                Scalar::I32 => Some(AttributeType::I32),
                Scalar::U32 => Some(AttributeType::U32),
                _ => None,
            },
            TypeInner::Vector { size, scalar } if scalar.kind == ScalarKind::Float => {
                match (*size, scalar.width) {
                    (VectorSize::Bi, 4) => Some(AttributeType::Vec2F32),
                    (VectorSize::Tri, 4) => Some(AttributeType::Vec3F32),
                    (VectorSize::Quad, 4) => Some(AttributeType::Vec4F32),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn wgsl(self) -> &'static str {
        match self {
            AttributeType::F32 => "f32",
            AttributeType::I32 => "i32",
            AttributeType::U32 => "u32",
            AttributeType::Vec2F32 => "vec2<f32>",
            AttributeType::Vec3F32 => "vec3<f32>",
            AttributeType::Vec4F32 => "vec4<f32>",
        }
    }
}

/// The type `role` has in `dimension`.
pub fn role_type(role: ElementRole, dimension: Dimension) -> AttributeType {
    match role {
        ElementRole::Position | ElementRole::Velocity | ElementRole::Scale => dimension.vec(),
        ElementRole::Rotation => dimension.rotation(),
        // TODO(Particles) in the GPU colour encoding of the colour model, once a rule reads one.
        ElementRole::Color => AttributeType::Vec4F32,
        ElementRole::Opacity | ElementRole::Age | ElementRole::Lifetime | ElementRole::Radius => {
            AttributeType::F32
        }
        ElementRole::Size => AttributeType::Vec2F32,
        ElementRole::Id => AttributeType::U32,
    }
}

/// The type of the `force` a rule's `force` stage writes: a `Vec`, summed over the rules.
pub fn force_type(dimension: Dimension) -> AttributeType {
    dimension.vec()
}

/// The value a particle has for `role` when nothing writes it, as WGSL of [`role_type`]: white,
/// opaque, of scale 1, unrotated, still, at the origin, living forever.
pub fn role_default_wgsl(role: ElementRole, dimension: Dimension) -> String {
    let ty = role_type(role, dimension).wgsl();
    match role {
        ElementRole::Position | ElementRole::Velocity | ElementRole::Age | ElementRole::Id => {
            format!("{ty}()")
        }
        ElementRole::Scale | ElementRole::Opacity | ElementRole::Radius | ElementRole::Size => {
            format!("{ty}(1.0)")
        }
        ElementRole::Color => "vec4<f32>(1.0)".to_owned(),
        ElementRole::Rotation => match dimension {
            Dimension::Two => "0.0".to_owned(),
            // The identity quaternion: no axis, a real part of 1.
            Dimension::Three => "vec4<f32>(0.0, 0.0, 0.0, 1.0)".to_owned(),
        },
        // `bitcast` of +inf: WGSL has no infinite literal.
        ElementRole::Lifetime => "bitcast<f32>(0x7f800000u)".to_owned(),
    }
}
