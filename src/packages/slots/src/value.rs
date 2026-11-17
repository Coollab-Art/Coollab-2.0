// The authoring vocabulary: 64-bit, and deliberately without an unsigned
// integer - see `162-Value Widths and Shader Types.md`. A shader's 32-bit
// encodings are an `Encoding`, not a `Value`.
// See `53-Variable System Refactor.md`, `58-MIDI Controller.md` and `85-IrGraph and OpList.md`
use utils::{Error, Result, internal_error, user_error};

use crate::val_angle::*;
use crate::val_bool::*;
use crate::val_color::*;
use crate::val_date::*;
use crate::val_depth::*;
use crate::val_direction2d::*;
use crate::val_direction3d::*;
use crate::val_displacement2d::*;
use crate::val_duration::*;
use crate::val_enum::*;
use crate::val_event::*;
use crate::val_frame_index::*;
use crate::val_frequency::*;
use crate::val_image_size::*;
use crate::val_int_vector2::*;
use crate::val_int_vector3::*;
use crate::val_int_vector4::*;
use crate::val_integer::*;
use crate::val_length::*;
use crate::val_matrix3::*;
use crate::val_matrix4::*;
use crate::val_normalized::*;
use crate::val_number::*;
use crate::val_path::*;
use crate::val_phase::*;
use crate::val_position2d::*;
use crate::val_position3d::*;
use crate::val_relative_depth::*;
use crate::val_rich_text::*;
use crate::val_rotation2d::*;
use crate::val_sdr_color::*;
use crate::val_signed_normalized::*;
use crate::val_size2d::*;
use crate::val_text::*;
use crate::val_time::*;
use crate::val_time_point::*;
use crate::val_vector2::*;
use crate::val_vector3::*;
use crate::val_vector4::*;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

/// Single source of truth for the value variant list. Invokes `$callback` with
/// `Variant => ValueType, MetadataType;` for every value type, so the parallel
/// projections (`Value`, `ValueMetadata`, `ValueWithMetadata`, `ValueRef`,
/// `ValueMutRef`) and their conversions stay in sync. Adding a value type is a
/// one-line edit here. See `85-IrGraph and OpList.md`.
#[macro_export]
macro_rules! for_each_value_variant {
    ($callback:ident) => {
        $callback! {
            Number => NumberValue, NumberMetadata;
            Integer => IntegerValue, IntegerMetadata;
            Enum => EnumValue, EnumMetadata;
            Bool => BoolValue, BoolMetadata;
            Event => EventValue, EventMetadata;
            Vector2 => Vector2Value, Vector2Metadata;
            Vector3 => Vector3Value, Vector3Metadata;
            Vector4 => Vector4Value, Vector4Metadata;
            IntVector2 => IntVector2Value, IntVector2Metadata;
            IntVector3 => IntVector3Value, IntVector3Metadata;
            IntVector4 => IntVector4Value, IntVector4Metadata;
            Matrix3 => Matrix3Value, Matrix3Metadata;
            Matrix4 => Matrix4Value, Matrix4Metadata;
            Color => ColorValue, ColorMetadata;
            Date => DateValue, DateMetadata;
            Time => TimeValue, TimeMetadata;
            FrameIndex => FrameIndexValue, FrameIndexMetadata;
            Text => TextValue, TextMetadata;
            RichText => RichTextValue, RichTextMetadata;
            Path => PathValue, PathMetadata;
            ImageSize => ImageSizeValue, ImageSizeMetadata;
            Angle => AngleValue, AngleMetadata;
            Depth => DepthValue, DepthMetadata;
            Direction2D => Direction2DValue, Direction2DMetadata;
            Direction3D => Direction3DValue, Direction3DMetadata;
            Displacement2D => Displacement2DValue, Displacement2DMetadata;
            Duration => DurationValue, DurationMetadata;
            Frequency => FrequencyValue, FrequencyMetadata;
            Length => LengthValue, LengthMetadata;
            Normalized => NormalizedValue, NormalizedMetadata;
            Phase => PhaseValue, PhaseMetadata;
            Position2D => Position2DValue, Position2DMetadata;
            Position3D => Position3DValue, Position3DMetadata;
            RelativeDepth => RelativeDepthValue, RelativeDepthMetadata;
            Rotation2D => Rotation2DValue, Rotation2DMetadata;
            SdrColor => SdrColorValue, SdrColorMetadata;
            SignedNormalized => SignedNormalizedValue, SignedNormalizedMetadata;
            Size2D => Size2DValue, Size2DMetadata;
            TimePoint => TimePointValue, TimePointMetadata;
        }
    };
}

macro_rules! define_value_types {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
        pub enum ValueWithMetadata {
            $($variant($value, $meta),)*
        }

        #[derive(Serialize, Deserialize, Debug, Clone, PartialEq, schemars::JsonSchema)]
        pub enum Value {
            $($variant($value),)*
        }

        #[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
        pub enum ValueMetadata {
            $($variant($meta),)*
        }

        pub enum ValueRef<'a> {
            $($variant(&'a $value),)*
        }

        pub enum ValueMutRef<'a> {
            $($variant(&'a mut $value),)*
        }

        impl ValueRef<'_> {
            /// The variant's name (`"Vector2"`, `"Time"`, ...), for error messages.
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

        impl ValueWithMetadata {
            pub fn value(&self) -> ValueRef<'_> {
                match self {
                    $(Self::$variant(value, _) => ValueRef::$variant(value),)*
                }
            }

            /// The owned value, dropping the metadata.
            pub fn to_value(&self) -> Value {
                match self {
                    $(Self::$variant(value, _) => Value::$variant(value.clone()),)*
                }
            }

            pub fn value_mut(&mut self) -> ValueMutRef<'_> {
                match self {
                    $(Self::$variant(value, _) => ValueMutRef::$variant(value),)*
                }
            }

            /// Keeps the existing metadata intact. Errors when the new value's
            /// variant isn't the current one.
            pub fn set_value(&mut self, new_value: &Value) -> Result<()> {
                match (self, new_value) {
                    $((Self::$variant(value, _), Value::$variant(new)) => *value = new.clone(),)*
                    (current, new) => {
                        return Err(internal_error!(
                            "cannot set a {} value on a {} variable",
                            ValueRef::from(new).variant_name(),
                            current.value().variant_name()
                        ));
                    }
                }
                Ok(())
            }
        }

        impl ValueMetadata {
            /// The variant's name (`"Vector2"`, `"Time"`, ...), for error messages.
            pub fn variant_name(&self) -> &'static str {
                match self {
                    $(ValueMetadata::$variant(..) => stringify!($variant),)*
                }
            }

            /// The value this metadata declares as its default - the initial
            /// value for anything driven by this metadata (e.g. a fresh variable).
            pub fn default_value(&self) -> Value {
                match self {
                    $(Self::$variant(meta) => Value::$variant(meta.default_value()),)*
                }
            }

            /// This metadata paired with its own default as the current value.
            pub fn with_default_value(&self) -> ValueWithMetadata {
                match self {
                    $(Self::$variant(meta) => ValueWithMetadata::$variant(meta.default_value(), meta.clone()),)*
                }
            }
        }
    };
}

for_each_value_variant!(define_value_types);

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
        ValueRef::Time(value) => hasher.write(bytemuck::bytes_of(&value.time_in_nanoseconds_i64())),
        ValueRef::FrameIndex(value) => hasher.write(bytemuck::bytes_of(&value.frame_index())),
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
        ValueRef::ImageSize(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Normalized(NormalizedValue(scalar))
        | ValueRef::SignedNormalized(SignedNormalizedValue(scalar))
        | ValueRef::Angle(AngleValue(scalar))
        | ValueRef::Phase(PhaseValue(scalar))
        | ValueRef::Length(LengthValue(scalar))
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
        | ValueRef::Direction3D(Direction3DValue(vector)) => {
            hasher.write(bytemuck::bytes_of(vector))
        }
        ValueRef::TimePoint(TimePointValue(nanoseconds))
        | ValueRef::Duration(DurationValue(nanoseconds)) => {
            hasher.write(bytemuck::bytes_of(nanoseconds))
        }
        ValueRef::SdrColor(value) => hasher.write(bytemuck::bytes_of(&value.0)),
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
        ValueRef::Normalized(NormalizedValue(scalar))
        | ValueRef::SignedNormalized(SignedNormalizedValue(scalar))
        | ValueRef::Angle(AngleValue(scalar))
        | ValueRef::Phase(PhaseValue(scalar))
        | ValueRef::Length(LengthValue(scalar))
        | ValueRef::Rotation2D(Rotation2DValue(scalar))
        | ValueRef::Frequency(FrequencyValue(scalar))
        | ValueRef::Depth(DepthValue(scalar))
        | ValueRef::RelativeDepth(RelativeDepthValue(scalar)) => Ok(*scalar),
        ValueRef::Bool(value) => Ok(if value.0 { 1.0 } else { 0.0 }),
        ValueRef::Event(value) => Ok(if value.triggered() { 1.0 } else { 0.0 }),
        ValueRef::FrameIndex(value) => Ok(value.frame_index() as f64),
        ValueRef::Enum(value) => value.as_int().map(|as_int| as_int as f64).ok_or_else(|| {
            not_a_number("is not one of its listed options, so it has no underlying number")
        }),
        // Not "can't be a number" but "must not be one implicitly": the unit is
        // the caller's to choose, via the dedicated time-to-float conversion.
        ValueRef::Time(_) | ValueRef::TimePoint(_) | ValueRef::Duration(_) => Err(not_a_number(
            "carries a unit - convert it with a time-to-float node first, to choose the component and the unit",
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
        | ValueRef::SdrColor(_)
        | ValueRef::Position2D(_)
        | ValueRef::Displacement2D(_)
        | ValueRef::Direction2D(_)
        | ValueRef::Size2D(_)
        | ValueRef::Position3D(_)
        | ValueRef::Direction3D(_)
        | ValueRef::ImageSize(_) => Err(not_a_number(
            "holds several numbers - pick a single component out of it first",
        )),
        ValueRef::Date(_) | ValueRef::Text(_) | ValueRef::RichText(_) | ValueRef::Path(_) => {
            Err(not_a_number("is not a number"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::hash::DefaultHasher;

    /// The schema describes the glam-backed values as plain arrays (their
    /// `#[schemars(with = ..)]`), which holds only while glam serializes them
    /// that way - a promise to every client of `graph.set_pin_value`.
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

    /// `Time` carries a unit, so it must never coerce implicitly - callers have
    /// to pick a component and unit via the time-to-float conversion. It is a
    /// deliberate exclusion, not a missing arm, hence the contrast with `Float`.
    #[test]
    fn time_does_not_coerce_to_scalar() {
        let mut time = TimeValue::ZERO;
        time.set_time_in_nanoseconds_i64(5_000_000_000);
        let error = value_as_f64(&Value::Time(time))
            .expect_err("Time must not coerce - the unit is the caller's to choose")
            .to_string();
        // The message is a clause a caller prefixes with its own context, so it
        // has to lead with the type name and stay grammatical after a colon.
        assert!(error.starts_with("Time "), "{error}");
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
        }));
        let not_ten = Value::Enum(EnumValue::from_option(&EnumOption {
            as_int: 999,
            as_string: "ten".to_owned(),
        }));
        assert_ne!(hash_of([&ten]), hash_of([&not_ten]));
    }

    /// String values must participate in cache invalidation: a different
    /// value must hash differently (otherwise a node reading a String variable
    /// would serve stale output when the string changes).
    #[test]
    fn string_hash_changes_with_value() {
        let first =
            ValueWithMetadata::Text(TextValue("a/b.png".to_owned()), TextMetadata::default());
        let second =
            ValueWithMetadata::Text(TextValue("a/c.png".to_owned()), TextMetadata::default());
        assert_ne!(hash_of([first.value()]), hash_of([second.value()]));
    }

    /// A mismatched write is a bug in the caller, and must not be dropped
    /// silently - that leaves the variable at its old value with no trace.
    #[test]
    fn setting_a_mismatched_variant_errors_instead_of_dropping_the_write() {
        let mut value = ValueWithMetadata::Number(NumberValue(1.5), NumberMetadata::default());
        let error = value
            .set_value(&Value::Bool(BoolValue(true)))
            .expect_err("a Bool must not be settable on a Float");
        assert_eq!(error.kind(), utils::ErrorKind::Internal);
        assert_eq!(float_of(&value), 1.5);
    }

    #[test]
    fn setting_a_matching_variant_replaces_the_value() {
        let mut value = ValueWithMetadata::Number(NumberValue(1.5), NumberMetadata::default());
        value.set_value(&Value::Number(NumberValue(2.5))).unwrap();
        assert_eq!(float_of(&value), 2.5);
    }

    fn float_of(value: &ValueWithMetadata) -> f64 {
        let ValueRef::Number(float) = value.value() else {
            panic!("expected a Float");
        };
        float.0
    }
}
