// The authoring vocabulary: 64-bit, and deliberately without an unsigned
// integer - see `162-Value Widths and Shader Types.md`. A shader's 32-bit
// encodings are an `Encoding`, not a `Value`.
// See `53-Variable System Refactor.md`, `58-MIDI Controller.md` and `85-IrGraph and OpList.md`
use crate::{ResolvedFit, Stored, ValueType};
use std::path::PathBuf;
use utils::{Error, OptionExt, ResultExt, user_error};
use utils::{ImageSize, Result};

use crate::val_angle::*;
use crate::val_bool::*;
use crate::val_color::*;
use crate::val_date::*;
use crate::val_depth::*;
use crate::val_direction2d::*;
use crate::val_direction3d::*;
use crate::val_displacement2d::*;
use crate::val_displacement3d::*;
use crate::val_duration::*;
use crate::val_enum::*;
use crate::val_event::*;
use crate::val_frequency::*;
use crate::val_image_size::*;
use crate::val_image_storage::*;
use crate::val_int_vector2::*;
use crate::val_int_vector3::*;
use crate::val_int_vector4::*;
use crate::val_integer::*;
use crate::val_length::*;
use crate::val_matrix3::*;
use crate::val_matrix4::*;
use crate::val_number::*;
use crate::val_opacity::*;
use crate::val_path::*;
use crate::val_percentage::*;
use crate::val_position2d::*;
use crate::val_position3d::*;
use crate::val_radiance::*;
use crate::val_relative_depth::*;
use crate::val_rich_text::*;
use crate::val_rotation2d::*;
use crate::val_rotation3d::*;
use crate::val_signed_distance::*;
use crate::val_signed_percentage::*;
use crate::val_size2d::*;
use crate::val_text::*;
use crate::val_time_point::*;
use crate::val_vector2::*;
use crate::val_vector3::*;
use crate::val_vector4::*;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

/// Single source of truth for the value variant list. Invokes `$callback` with
/// `Variant => ValueType;` for every value type, so the parallel projections
/// (`Value`, `ValueRef`, `ValueMutRef`) and their conversions stay in sync.
/// Adding a value type is a one-line edit here. See `85-IrGraph and OpList.md`.
#[macro_export]
macro_rules! for_each_value_variant {
    ($callback:ident) => {
        $callback! {
            Number => NumberValue;
            Integer => IntegerValue;
            Enum => EnumValue;
            Bool => BoolValue;
            Event => EventValue;
            Vector2 => Vector2Value;
            Vector3 => Vector3Value;
            Vector4 => Vector4Value;
            IntVector2 => IntVector2Value;
            IntVector3 => IntVector3Value;
            IntVector4 => IntVector4Value;
            Matrix3 => Matrix3Value;
            Matrix4 => Matrix4Value;
            Color => ColorValue;
            Date => DateValue;
            Text => TextValue;
            RichText => RichTextValue;
            Path => PathValue;
            ImageSize => ImageSizeValue;
            ImageStorage => ImageStorageValue;
            Angle => AngleValue;
            Depth => DepthValue;
            Direction2D => Direction2DValue;
            Direction3D => Direction3DValue;
            Displacement2D => Displacement2DValue;
            Displacement3D => Displacement3DValue;
            Duration => DurationValue;
            Frequency => FrequencyValue;
            Length => LengthValue;
            SignedDistance => SignedDistanceValue;
            Percentage => PercentageValue;
            Position2D => Position2DValue;
            Position3D => Position3DValue;
            Radiance => RadianceValue;
            RelativeDepth => RelativeDepthValue;
            Rotation2D => Rotation2DValue;
            Rotation3D => Rotation3DValue;
            SignedPercentage => SignedPercentageValue;
            Opacity => OpacityValue;
            Size2D => Size2DValue;
            TimePoint => TimePointValue;
        }
    };
}

macro_rules! define_value_types {
    ($($variant:ident => $value:ty;)*) => {
        #[derive(Serialize, Deserialize, Debug, Clone, PartialEq, schemars::JsonSchema)]
        pub enum Value {
            $($variant($value),)*
        }

        pub enum ValueRef<'a> {
            $($variant(&'a $value),)*
        }

        pub enum ValueMutRef<'a> {
            $($variant(&'a mut $value),)*
        }

        impl Value {
            pub fn value_type(&self) -> ValueType {
                match self {
                    $(Value::$variant(..) => ValueType::$variant,)*
                }
            }
        }

        impl ValueRef<'_> {
            /// The variant's name (`"Vector2"`, `"TimePoint"`, ...), for error messages.
            pub fn variant_name(&self) -> &'static str {
                match self {
                    $(ValueRef::$variant(..) => stringify!($variant),)*
                }
            }
        }

        impl<'a> From<&'a Value> for ValueRef<'a> {
            fn from(value: &'a Value) -> Self {
                match value {
                    $(Value::$variant(value) => ValueRef::$variant(value),)*
                }
            }
        }

        impl<'a> From<&'a mut Value> for ValueMutRef<'a> {
            fn from(value: &'a mut Value) -> Self {
                match value {
                    $(Value::$variant(value) => ValueMutRef::$variant(value),)*
                }
            }
        }

        impl<'a> From<ValueMutRef<'a>> for ValueRef<'a> {
            fn from(value: ValueMutRef<'a>) -> Self {
                match value {
                    $(ValueMutRef::$variant(value) => ValueRef::$variant(value),)*
                }
            }
        }
    };
}

for_each_value_variant!(define_value_types);

impl Value {
    /// The variant's name (`"Vector2"`, `"TimePoint"`, ...), for error messages.
    pub fn variant_name(&self) -> &'static str {
        ValueRef::from(self).variant_name()
    }

    /// The one number it holds, for a ValueType made of one float (a Number, an
    /// Angle, ...).
    pub fn scalar(&self) -> Option<f64> {
        match self.float_components()? {
            [scalar] => Some(*scalar),
            _ => None,
        }
    }

    /// [`Self::scalar`], to change it.
    pub fn scalar_mut(&mut self) -> Option<&mut f64> {
        match self.float_components_mut()? {
            [scalar] => Some(scalar),
            _ => None,
        }
    }

    /// The floats it is made of, for a ValueType made of floats alone (a Number,
    /// a Vector3, a Position2D, ...): not a colour, whose channels are no
    /// coordinates, nor a matrix.
    pub fn float_components(&self) -> Option<&[f64]> {
        Some(match self {
            Value::Number(NumberValue(scalar))
            | Value::Percentage(PercentageValue(scalar))
            | Value::SignedPercentage(SignedPercentageValue(scalar))
            | Value::Opacity(OpacityValue(scalar))
            | Value::Angle(AngleValue(scalar))
            | Value::Length(LengthValue(scalar))
            | Value::SignedDistance(SignedDistanceValue(scalar))
            | Value::Rotation2D(Rotation2DValue(scalar))
            | Value::Frequency(FrequencyValue(scalar))
            | Value::Depth(DepthValue(scalar))
            | Value::RelativeDepth(RelativeDepthValue(scalar)) => std::slice::from_ref(scalar),
            Value::Vector2(Vector2Value(vector))
            | Value::Position2D(Position2DValue(vector))
            | Value::Displacement2D(Displacement2DValue(vector))
            | Value::Direction2D(Direction2DValue(vector))
            | Value::Size2D(Size2DValue(vector)) => vector.as_ref(),
            Value::Vector3(Vector3Value(vector))
            | Value::Position3D(Position3DValue(vector))
            | Value::Displacement3D(Displacement3DValue(vector))
            | Value::Direction3D(Direction3DValue(vector)) => vector.as_ref(),
            Value::Vector4(Vector4Value(vector)) | Value::Rotation3D(Rotation3DValue(vector)) => {
                vector.as_ref()
            }
            Value::Integer(_)
            | Value::Enum(_)
            | Value::Bool(_)
            | Value::Event(_)
            | Value::IntVector2(_)
            | Value::IntVector3(_)
            | Value::IntVector4(_)
            | Value::Matrix3(_)
            | Value::Matrix4(_)
            | Value::Color(_)
            | Value::Radiance(_)
            | Value::Date(_)
            | Value::Text(_)
            | Value::RichText(_)
            | Value::Path(_)
            | Value::ImageSize(_)
            | Value::ImageStorage(_)
            | Value::Duration(_)
            | Value::TimePoint(_) => return None,
        })
    }

    /// [`Self::float_components`], to change them: not a 3D rotation's, which a number changed
    /// alone would no longer keep of length 1.
    pub fn float_components_mut(&mut self) -> Option<&mut [f64]> {
        Some(match self {
            Value::Number(NumberValue(scalar))
            | Value::Percentage(PercentageValue(scalar))
            | Value::SignedPercentage(SignedPercentageValue(scalar))
            | Value::Opacity(OpacityValue(scalar))
            | Value::Angle(AngleValue(scalar))
            | Value::Length(LengthValue(scalar))
            | Value::SignedDistance(SignedDistanceValue(scalar))
            | Value::Rotation2D(Rotation2DValue(scalar))
            | Value::Frequency(FrequencyValue(scalar))
            | Value::Depth(DepthValue(scalar))
            | Value::RelativeDepth(RelativeDepthValue(scalar)) => std::slice::from_mut(scalar),
            Value::Vector2(Vector2Value(vector))
            | Value::Position2D(Position2DValue(vector))
            | Value::Displacement2D(Displacement2DValue(vector))
            | Value::Direction2D(Direction2DValue(vector))
            | Value::Size2D(Size2DValue(vector)) => vector.as_mut(),
            Value::Vector3(Vector3Value(vector))
            | Value::Position3D(Position3DValue(vector))
            | Value::Displacement3D(Displacement3DValue(vector))
            | Value::Direction3D(Direction3DValue(vector)) => vector.as_mut(),
            Value::Vector4(Vector4Value(vector)) => vector.as_mut(),
            Value::Rotation3D(_)
            | Value::Integer(_)
            | Value::Enum(_)
            | Value::Bool(_)
            | Value::Event(_)
            | Value::IntVector2(_)
            | Value::IntVector3(_)
            | Value::IntVector4(_)
            | Value::Matrix3(_)
            | Value::Matrix4(_)
            | Value::Color(_)
            | Value::Radiance(_)
            | Value::Date(_)
            | Value::Text(_)
            | Value::RichText(_)
            | Value::Path(_)
            | Value::ImageSize(_)
            | Value::ImageStorage(_)
            | Value::Duration(_)
            | Value::TimePoint(_) => return None,
        })
    }

    /// The integers it is made of, for an Integer or an integer vector.
    pub fn integer_components(&self) -> Option<&[i64]> {
        Some(match self {
            Value::Integer(IntegerValue(integer)) => std::slice::from_ref(integer),
            Value::IntVector2(IntVector2Value(vector)) => vector.as_ref(),
            Value::IntVector3(IntVector3Value(vector)) => vector.as_ref(),
            Value::IntVector4(IntVector4Value(vector)) => vector.as_ref(),
            _ => return None,
        })
    }

    /// [`Self::integer_components`], to change them.
    pub fn integer_components_mut(&mut self) -> Option<&mut [i64]> {
        Some(match self {
            Value::Integer(IntegerValue(integer)) => std::slice::from_mut(integer),
            Value::IntVector2(IntVector2Value(vector)) => vector.as_mut(),
            Value::IntVector3(IntVector3Value(vector)) => vector.as_mut(),
            Value::IntVector4(IntVector4Value(vector)) => vector.as_mut(),
            _ => return None,
        })
    }

    /// Its numbers, an integer's widened: [`Self::float_components`] or
    /// [`Self::integer_components`].
    pub fn numeric_components(&self) -> Option<Vec<f64>> {
        match (self.float_components(), self.integer_components()) {
            (Some(components), _) => Some(components.to_vec()),
            (None, Some(components)) => Some(
                components
                    .iter()
                    .map(|&component| component as f64)
                    .collect(),
            ),
            (None, None) => None,
        }
    }

    /// A Duration's or a TimePoint's seconds, the unit its domain is written in.
    pub fn time_in_seconds_f64(&self) -> Option<f64> {
        match self {
            Value::Duration(duration) => Some(duration.in_seconds_f64()),
            Value::TimePoint(time_point) => Some(time_point.in_seconds_f64()),
            _ => None,
        }
    }

    /// Each of its numbers brought into a domain by `fit`, an integer's
    /// rounded, a time's in seconds; `None` for a value holding no number.
    pub fn fitted(&self, fit: ResolvedFit) -> Option<Value> {
        match self {
            Value::Duration(duration) => {
                let seconds = fit.fitted(duration.in_seconds_f64());
                return Some(Value::Duration(DurationValue::from_seconds_f64(seconds)));
            }
            Value::TimePoint(time_point) => {
                let seconds = fit.fitted(time_point.in_seconds_f64());
                return Some(Value::TimePoint(TimePointValue::from_seconds_f64(seconds)));
            }
            _ => {}
        }
        if self.float_components().is_none() && self.integer_components().is_none() {
            return None;
        }
        let mut fitted = self.clone();
        if let Some(components) = fitted.float_components_mut() {
            for component in components {
                *component = fit.fitted(*component);
            }
        } else if let Some(components) = fitted.integer_components_mut() {
            for component in components {
                *component = fit.fitted(*component as f64).round() as i64;
            }
        }
        Some(fitted)
    }

    /// A value of `value_type` from its serialized payload without the ValueType around it: `9.81`
    /// for a Number, `[0, 1]` for a Vector2.
    pub fn from_payload(value_type: ValueType, payload: &serde_json::Value) -> Result<Value> {
        // Read apart to keep the fix of a quaternion of no direction, which serde's error loses.
        if value_type == ValueType::Rotation3D {
            let components: [f64; 4] = serde_json::from_value(payload.clone())
                .with_context(|| format!("reading {payload} as a {value_type:?}"))?;
            return Ok(Value::Rotation3D(Rotation3DValue::try_from(components)?));
        }
        // A `Value` is serialized tagged with its variant, named as its ValueType is.
        let value_type_name = serde_json::to_value(value_type).internal_context("naming a kind")?;
        let value_type_name = value_type_name
            .as_str()
            .internal_context("a kind is serialized as its name")?;
        let tagged = serde_json::Value::Object(
            [(value_type_name.to_owned(), payload.clone())]
                .into_iter()
                .collect(),
        );
        serde_json::from_value(tagged)
            .with_context(|| format!("reading {payload} as a {value_type:?}"))
    }

    /// A value of `value_type` each of whose float components is `number`, as WGSL's
    /// `vec2(1.0)`; `None` for one of no float component to set ([`Self::float_components_mut`]).
    pub fn splat(value_type: ValueType, number: f64) -> Option<Value> {
        let mut splatted = Value::default_of_value_type(value_type)?;
        splatted.float_components_mut()?.fill(number);
        Some(splatted)
    }

    /// A value of `value_type` whose float components are `components`; `None` for one made of
    /// other than floats ([`Self::float_components_mut`]), or of another count of them.
    pub fn with_float_components(value_type: ValueType, components: &[f64]) -> Option<Value> {
        let mut value = Value::default_of_value_type(value_type)?;
        let own = value.float_components_mut()?;
        if own.len() != components.len() {
            return None;
        }
        own.copy_from_slice(components);
        Some(value)
    }

    /// What a value of `value_type` starts at when nothing says otherwise: zero,
    /// black, the identity matrix, a Full HD image size... `None` for an
    /// Enum, whose options are its slot's, not its ValueType's.
    pub fn default_of_value_type(value_type: ValueType) -> Option<Value> {
        Some(match value_type {
            ValueType::Number => Value::Number(NumberValue(0.0)),
            ValueType::Integer | ValueType::Index => Value::Integer(IntegerValue(0)),
            ValueType::Enum => return None,
            ValueType::Bool => Value::Bool(BoolValue(false)),
            ValueType::Event => Value::Event(EventValue::default()),
            ValueType::Vector2 => Value::Vector2(Vector2Value(glam::DVec2::ZERO)),
            ValueType::Vector3 => Value::Vector3(Vector3Value(glam::DVec3::ZERO)),
            ValueType::Vector4 => Value::Vector4(Vector4Value(glam::DVec4::ZERO)),
            ValueType::IntVector2 => Value::IntVector2(IntVector2Value(glam::I64Vec2::ZERO)),
            ValueType::IntVector3 => Value::IntVector3(IntVector3Value(glam::I64Vec3::ZERO)),
            ValueType::IntVector4 => Value::IntVector4(IntVector4Value(glam::I64Vec4::ZERO)),
            ValueType::Matrix3 => Value::Matrix3(Matrix3Value(glam::DMat3::IDENTITY)),
            ValueType::Matrix4 => Value::Matrix4(Matrix4Value(glam::DMat4::IDENTITY)),
            ValueType::Color => Value::Color(ColorValue::BLACK),
            ValueType::Date => Value::Date(DateValue::ZERO),
            ValueType::Text => Value::Text(TextValue(String::new())),
            ValueType::RichText => Value::RichText(RichTextValue::default()),
            ValueType::Path => Value::Path(PathValue::new(PathBuf::new())),
            ValueType::ImageSize => Value::ImageSize(ImageSizeValue(ImageSize::FULL_HD)),
            ValueType::ImageStorage => {
                Value::ImageStorage(ImageStorageValue(Stored::SRGB_U8_STRAIGHT))
            }
            ValueType::Angle => Value::Angle(AngleValue(0.0)),
            ValueType::Depth => Value::Depth(DepthValue(0.0)),
            // A unit vector: a zero one would normalize to NaN.
            ValueType::Direction2D => Value::Direction2D(Direction2DValue(glam::DVec2::X)),
            ValueType::Direction3D => Value::Direction3D(Direction3DValue(glam::DVec3::Z)),
            ValueType::Displacement2D => {
                Value::Displacement2D(Displacement2DValue(glam::DVec2::ZERO))
            }
            ValueType::Displacement3D => {
                Value::Displacement3D(Displacement3DValue(glam::DVec3::ZERO))
            }
            ValueType::Duration => Value::Duration(DurationValue(0)),
            ValueType::Frequency => Value::Frequency(FrequencyValue(0.0)),
            ValueType::Length => Value::Length(LengthValue(0.0)),
            ValueType::SignedDistance => Value::SignedDistance(SignedDistanceValue(0.0)),
            ValueType::Percentage => Value::Percentage(PercentageValue(0.0)),
            ValueType::Position2D => Value::Position2D(Position2DValue(glam::DVec2::ZERO)),
            ValueType::Position3D => Value::Position3D(Position3DValue(glam::DVec3::ZERO)),
            ValueType::RelativeDepth => Value::RelativeDepth(RelativeDepthValue(0.0)),
            ValueType::Rotation2D => Value::Rotation2D(Rotation2DValue(0.0)),
            ValueType::Rotation3D => Value::Rotation3D(Rotation3DValue::IDENTITY),
            ValueType::Radiance => Value::Radiance(RadianceValue::BLACK),
            ValueType::SignedPercentage => Value::SignedPercentage(SignedPercentageValue(0.0)),
            ValueType::Opacity => Value::Opacity(OpacityValue(0.0)),
            ValueType::Size2D => Value::Size2D(Size2DValue(glam::DVec2::ZERO)),
            ValueType::TimePoint => Value::TimePoint(TimePointValue(0)),
        })
    }
}

/// By content: a float by its bytes, so `-0.0` and `0.0` differ and a `NaN`
/// equals itself. It tells apart values `==` treats as equal (`-0.0` and
/// `0.0`), so it must never back an `Eq`.
impl Hash for Value {
    fn hash<H: Hasher>(&self, hasher: &mut H) {
        hash_value(self, hasher);
    }
}

/// The variant first, by name rather than by position (a key outlives a
/// reordering of the variants), so `Int(0)` and `Float(0.0)` differ. Text is
/// prefixed by its length, so two values hashed in sequence differ wherever
/// the split between them falls.
pub fn hash_value<'a>(value: impl Into<ValueRef<'a>>, hasher: &mut dyn Hasher) {
    let value = value.into();
    hasher.write(value.variant_name().as_bytes());
    match value {
        ValueRef::Enum(value) => value.hash_into(hasher),
        ValueRef::Number(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Integer(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Bool(value) => hasher.write_u8(value.0 as u8),
        ValueRef::Event(value) => hasher.write_u8(value.triggered() as u8),
        ValueRef::Vector2(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Vector3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Vector4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::IntVector2(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::IntVector3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::IntVector4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Matrix3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Matrix4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Color(value) => hasher.write(bytemuck::bytes_of(value)),
        ValueRef::Date(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Text(value) => hash_text(&value.0, hasher),
        ValueRef::RichText(value) => {
            hasher.write_usize(value.0.len());
            for char_data in &value.0 {
                hasher.write_u32(char_data.character as u32);
                hasher.write_u8(char_data.bold as u8);
                hasher.write_u8(char_data.italic as u8);
                hasher.write(bytemuck::bytes_of(&char_data.font_size));
                hasher.write_u8(char_data.font_unit as u8);
                hasher.write(bytemuck::bytes_of(&char_data.color));
                hasher.write(bytemuck::bytes_of(&char_data.translation));
                hasher.write(bytemuck::bytes_of(&char_data.scale));
                hasher.write(bytemuck::bytes_of(&char_data.rotation));
            }
        }
        ValueRef::Path(value) => hash_text(&value.raw().to_string_lossy(), hasher),
        ValueRef::ImageStorage(value) => value.0.hash(&mut &mut *hasher),
        ValueRef::ImageSize(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Percentage(PercentageValue(scalar))
        | ValueRef::SignedPercentage(SignedPercentageValue(scalar))
        | ValueRef::Opacity(OpacityValue(scalar))
        | ValueRef::Angle(AngleValue(scalar))
        | ValueRef::Length(LengthValue(scalar))
        | ValueRef::SignedDistance(SignedDistanceValue(scalar))
        | ValueRef::Rotation2D(Rotation2DValue(scalar))
        | ValueRef::Frequency(FrequencyValue(scalar))
        | ValueRef::Depth(DepthValue(scalar))
        | ValueRef::RelativeDepth(RelativeDepthValue(scalar)) => {
            hasher.write(bytemuck::bytes_of(scalar))
        }
        ValueRef::Position2D(Position2DValue(vector))
        | ValueRef::Displacement2D(Displacement2DValue(vector))
        | ValueRef::Direction2D(Direction2DValue(vector))
        | ValueRef::Size2D(Size2DValue(vector)) => hasher.write(bytemuck::bytes_of(vector)),
        ValueRef::Position3D(Position3DValue(vector))
        | ValueRef::Displacement3D(Displacement3DValue(vector))
        | ValueRef::Direction3D(Direction3DValue(vector)) => {
            hasher.write(bytemuck::bytes_of(vector))
        }
        ValueRef::Rotation3D(Rotation3DValue(quaternion)) => {
            hasher.write(bytemuck::bytes_of(quaternion))
        }
        ValueRef::TimePoint(TimePointValue(nanoseconds))
        | ValueRef::Duration(DurationValue(nanoseconds)) => {
            hasher.write(bytemuck::bytes_of(nanoseconds))
        }
        ValueRef::Radiance(value) => hasher.write(bytemuck::bytes_of(value)),
    }
}

pub(crate) fn hash_text(text: &str, hasher: &mut dyn Hasher) {
    hasher.write_usize(text.len());
    hasher.write(text.as_bytes());
}

/// Coerces a value to a scalar. The `Err` explains why the value isn't one
/// number and how to get one, so a caller only prepends its own context (which
/// variable, which expression).
pub fn value_as_f64<'a>(value: impl Into<ValueRef<'a>>) -> Result<f64> {
    let value = value.into();
    // No article before the variant name: "an Enum"/"a Vec2" would need to vary,
    // and the caller prepends its own context in front of this.
    let not_a_number = |detail: &str| -> Error { user_error!("{} {detail}", value.variant_name()) };
    match value {
        ValueRef::Number(value) => Ok(value.0),
        ValueRef::Integer(value) => Ok(value.0 as f64),
        ValueRef::Percentage(PercentageValue(scalar))
        | ValueRef::SignedPercentage(SignedPercentageValue(scalar))
        | ValueRef::Opacity(OpacityValue(scalar))
        | ValueRef::Angle(AngleValue(scalar))
        | ValueRef::Length(LengthValue(scalar))
        | ValueRef::SignedDistance(SignedDistanceValue(scalar))
        | ValueRef::Rotation2D(Rotation2DValue(scalar))
        | ValueRef::Frequency(FrequencyValue(scalar))
        | ValueRef::Depth(DepthValue(scalar))
        | ValueRef::RelativeDepth(RelativeDepthValue(scalar)) => Ok(*scalar),
        ValueRef::Bool(value) => Ok(crate::bool_as_number(value.0)),
        ValueRef::Event(value) => Ok(if value.triggered() { 1.0 } else { 0.0 }),
        ValueRef::Enum(value) => value.as_int().map(|as_int| as_int as f64).ok_or_else(|| {
            not_a_number("is not one of its listed options, so it has no underlying number")
        }),
        // Not "can't be a number" but "must not be one implicitly": the unit is
        // the caller's to choose.
        ValueRef::TimePoint(_) | ValueRef::Duration(_) => Err(not_a_number(
            "carries a unit - convert it to a number first, choosing the unit",
        )),
        ValueRef::Vector2(_)
        | ValueRef::Vector3(_)
        | ValueRef::Vector4(_)
        | ValueRef::IntVector2(_)
        | ValueRef::IntVector3(_)
        | ValueRef::IntVector4(_)
        | ValueRef::Matrix3(_)
        | ValueRef::Matrix4(_)
        | ValueRef::Color(_)
        | ValueRef::Radiance(_)
        | ValueRef::Position2D(_)
        | ValueRef::Displacement2D(_)
        | ValueRef::Displacement3D(_)
        | ValueRef::Direction2D(_)
        | ValueRef::Size2D(_)
        | ValueRef::Position3D(_)
        | ValueRef::Direction3D(_)
        | ValueRef::Rotation3D(_)
        | ValueRef::ImageSize(_) => Err(not_a_number(
            "holds several numbers - pick a single component out of it first",
        )),
        ValueRef::Date(_)
        | ValueRef::Text(_)
        | ValueRef::RichText(_)
        | ValueRef::Path(_)
        | ValueRef::ImageStorage(_) => Err(not_a_number("is not a number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::hash::DefaultHasher;

    /// The schema describes the glam-backed values as plain arrays (their
    /// `#[schemars(with = ..)]`), which holds only while glam serializes them
    /// that way - a promise to every client of `graph.set_slot_value`.
    #[test]
    fn glam_backed_values_are_the_arrays_their_schema_declares() {
        let cases = [
            (
                Value::Vector2(Vector2Value(glam::DVec2::new(1.0, 2.0))),
                json!({ "Vector2": [1.0, 2.0] }),
            ),
            (
                Value::IntVector3(IntVector3Value(glam::I64Vec3::new(1, 2, 3))),
                json!({ "IntVector3": [1, 2, 3] }),
            ),
            (
                Value::Matrix3(Matrix3Value(glam::DMat3::IDENTITY)),
                json!({ "Matrix3": [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] }),
            ),
            (
                Value::Date(DateValue(glam::DVec4::new(1.0, 2.0, 3.0, 4.0))),
                json!({ "Date": [1.0, 2.0, 3.0, 4.0] }),
            ),
        ];
        for (value, expected) in cases {
            assert_eq!(serde_json::to_value(&value).unwrap(), expected);
            let back: Value = serde_json::from_value(expected.clone()).unwrap();
            assert_eq!(back, value);
        }
    }

    #[test]
    fn a_number_splats_into_each_float_component() {
        assert_eq!(
            Value::splat(ValueType::Position2D, 1.0),
            Some(Value::Position2D(Position2DValue(glam::DVec2::ONE)))
        );
        assert_eq!(
            Value::splat(ValueType::Vector4, 2.0),
            Some(Value::Vector4(Vector4Value(glam::DVec4::splat(2.0))))
        );
        assert_eq!(
            Value::splat(ValueType::Length, 3.0),
            Some(Value::Length(LengthValue(3.0)))
        );
        // No float component to set, or one a lone number changed would break.
        for value_type in [ValueType::Integer, ValueType::Color, ValueType::Rotation3D] {
            assert_eq!(Value::splat(value_type, 1.0), None);
        }
    }

    /// A time carries a unit, so it must never coerce implicitly - callers
    /// have to pick the unit. It is a deliberate exclusion, not a missing arm,
    /// hence the contrast with `Number`.
    #[test]
    fn time_does_not_coerce_to_scalar() {
        let error = value_as_f64(&Value::TimePoint(TimePointValue(5_000_000_000)))
            .expect_err("a time must not coerce - the unit is the caller's to choose")
            .to_string();
        // The message is a clause a caller prefixes with its own context, so it
        // has to lead with the type name and stay grammatical after a colon.
        assert!(error.starts_with("TimePoint "), "{error}");
        assert_eq!(
            value_as_f64(&Value::Number(NumberValue(5.0))).ok(),
            Some(5.0)
        );
    }

    /// `values` hashed in sequence, as a derived hash does.
    fn hash_of<'a>(values: impl IntoIterator<Item = impl Into<ValueRef<'a>>>) -> u64 {
        let mut hasher = DefaultHasher::new();
        for value in values {
            hash_value(value, &mut hasher);
        }
        hasher.finish()
    }

    /// A content-addressed cache keys on the hash alone, so two values of
    /// different types that share their bytes must not collide.
    #[test]
    fn values_of_different_types_hash_differently() {
        let zeros = [
            Value::Integer(IntegerValue(0)),
            Value::Number(NumberValue(0.0)),
            Value::Bool(BoolValue(false)),
        ];
        for (index, first) in zeros.iter().enumerate() {
            for second in zeros.iter().skip(index + 1) {
                assert_ne!(
                    hash_of([first]),
                    hash_of([second]),
                    "{first:?} and {second:?}"
                );
            }
        }
    }

    /// Values are hashed in sequence inside a derived hash: where the text
    /// splits between two of them must change the hash.
    #[test]
    fn two_texts_in_sequence_hash_by_where_they_split() {
        let text = |text: &str| Value::Text(TextValue(text.to_owned()));
        assert_ne!(
            hash_of(&[text("a"), text("bc")]),
            hash_of(&[text("ab"), text("c")])
        );
    }

    #[test]
    fn enum_hash_uses_underlying_int() {
        // Same label, different underlying int: the hash must distinguish them.
        let ten = Value::Enum(EnumValue::from_option(&EnumOption {
            as_int: 10,
            as_string: "ten".to_owned(),
            shown_as: None,
        }));
        let not_ten = Value::Enum(EnumValue::from_option(&EnumOption {
            as_int: 999,
            as_string: "ten".to_owned(),
            shown_as: None,
        }));
        assert_ne!(hash_of([&ten]), hash_of([&not_ten]));
    }

    /// String values must participate in cache invalidation: a different
    /// value must hash differently (otherwise an op reading a String variable
    /// would serve stale output when the string changes).
    #[test]
    fn string_hash_changes_with_value() {
        let first = Value::Text(TextValue("a/b.png".to_owned()));
        let second = Value::Text(TextValue("a/c.png".to_owned()));
        assert_ne!(hash_of([&first]), hash_of([&second]));
    }

    /// Every ValueType but an Enum starts at a value of the ValueType it is held as.
    #[test]
    fn each_kind_s_default_is_of_that_kind() {
        use strum::IntoEnumIterator;
        for value_type in ValueType::iter() {
            let held = value_type.held_as();
            match Value::default_of_value_type(value_type) {
                Some(value) => {
                    assert_eq!(value.variant_name(), format!("{held:?}"), "{value_type:?}")
                }
                None => assert_eq!(value_type, ValueType::Enum),
            }
        }
    }
}
