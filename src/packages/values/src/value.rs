// See `53-Variable System Refactor.md`, `58-MIDI Controller.md` and `85-IrGraph and OpList.md`
use crate::val_bool::*;
use crate::val_color::*;
use crate::val_date::*;
use crate::val_enum::*;
use crate::val_event::*;
use crate::val_float::*;
use crate::val_frame_index::*;
use crate::val_image_size::*;
use crate::val_int::*;
use crate::val_ivec2::*;
use crate::val_ivec3::*;
use crate::val_ivec4::*;
use crate::val_mat3::*;
use crate::val_mat4::*;
use crate::val_path::*;
use crate::val_string::*;
use crate::val_time::*;
use crate::val_uint::*;
use crate::val_uvec2::*;
use crate::val_uvec3::*;
use crate::val_uvec4::*;
use crate::val_vec2::*;
use crate::val_vec3::*;
use crate::val_vec4::*;
use serde::{Deserialize, Serialize};
use std::hash::Hasher;

/// Single source of truth for the value variant list. Invokes `$callback` with
/// `Variant => ValueType, MetadataType;` for every value type, so the parallel
/// projections (`Value`, `ValueMetadata`, `ValueWithMetadata`, `ValueRef`,
/// `ValueMutRef`) and their conversions stay in sync. Adding a value type is a
/// one-line edit here. See `85-IrGraph and OpList.md`.
#[macro_export]
macro_rules! for_each_value_variant {
    ($callback:ident) => {
        $callback! {
            Float => FloatValue, FloatMetadata;
            Int => IntValue, IntMetadata;
            Uint => UintValue, UintMetadata;
            Enum => EnumValue, EnumMetadata;
            Bool => BoolValue, BoolMetadata;
            Event => EventValue, EventMetadata;
            Vec2 => Vec2Value, Vec2Metadata;
            Vec3 => Vec3Value, Vec3Metadata;
            Vec4 => Vec4Value, Vec4Metadata;
            IVec2 => IVec2Value, IVec2Metadata;
            IVec3 => IVec3Value, IVec3Metadata;
            IVec4 => IVec4Value, IVec4Metadata;
            UVec2 => UVec2Value, UVec2Metadata;
            UVec3 => UVec3Value, UVec3Metadata;
            UVec4 => UVec4Value, UVec4Metadata;
            Mat3 => Mat3Value, Mat3Metadata;
            Mat4 => Mat4Value, Mat4Metadata;
            Color => ColorValue, ColorMetadata;
            Date => DateValue, DateMetadata;
            Time => TimeValue, TimeMetadata;
            FrameIndex => FrameIndexValue, FrameIndexMetadata;
            String => StringValue, StringMetadata;
            Path => PathValue, PathMetadata;
            ImageSize => ImageSizeValue, ImageSizeMetadata;
        }
    };
}

macro_rules! define_value_types {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        #[derive(Serialize, Deserialize, Debug, Clone)]
        pub enum ValueWithMetadata {
            $($variant($value, $meta),)*
        }

        #[derive(Serialize, Deserialize, Debug, Clone)]
        pub enum Value {
            $($variant($value),)*
        }

        #[derive(Serialize, Deserialize, Debug, Clone)]
        pub enum ValueMetadata {
            $($variant($meta),)*
        }

        pub enum ValueRef<'a> {
            $($variant(&'a $value),)*
        }

        pub enum ValueMutRef<'a> {
            $($variant(&'a mut $value),)*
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

            /// Keeps the existing metadata intact.
            pub fn set_value(&mut self, new_value: &Value) {
                match (self, new_value) {
                    $((Self::$variant(value, _), Value::$variant(new)) => *value = new.clone(),)*
                    _ => {
                        debug_assert!(
                            false,
                            "Mismatched ValueWithMetadata and Value variants in set_value()"
                        );
                    }
                }
            }
        }
    };
}

for_each_value_variant!(define_value_types);

pub fn hash_value<'a>(value: impl Into<ValueRef<'a>>, hasher: &mut dyn Hasher) {
    match value.into() {
        ValueRef::Enum(value) => value.hash_into(hasher),
        ValueRef::Float(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Int(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Uint(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Bool(value) => hasher.write_u8(value.0 as u8),
        ValueRef::Event(value) => hasher.write_u8(value.triggered() as u8),
        ValueRef::Vec2(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Vec3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Vec4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::IVec2(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::IVec3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::IVec4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::UVec2(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::UVec3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::UVec4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Mat3(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Mat4(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Color(value) => hasher.write(bytemuck::bytes_of(value)),
        ValueRef::Date(value) => hasher.write(bytemuck::bytes_of(&value.0)),
        ValueRef::Time(value) => hasher.write(bytemuck::bytes_of(&value.time_in_nanoseconds_i64())),
        ValueRef::FrameIndex(value) => hasher.write(bytemuck::bytes_of(&value.frame_index())),
        ValueRef::String(value) => hasher.write(value.0.as_bytes()),
        ValueRef::Path(value) => hasher.write(value.raw().to_string_lossy().as_bytes()),
        ValueRef::ImageSize(value) => hasher.write(bytemuck::bytes_of(&value.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::DefaultHasher;

    #[test]
    fn enum_hash_uses_underlying_int() {
        fn hash_of(value: &Value) -> u64 {
            let mut hasher = DefaultHasher::new();
            hash_value(value, &mut hasher);
            hasher.finish()
        }
        // Same label, different underlying int: the hash must distinguish them.
        let a = Value::Enum(EnumValue::from_option(&EnumOption {
            as_int: 10,
            as_string: "ten".to_owned(),
        }));
        let b = Value::Enum(EnumValue::from_option(&EnumOption {
            as_int: 999,
            as_string: "ten".to_owned(),
        }));
        assert_ne!(hash_of(&a), hash_of(&b));
    }

    /// String values must participate in cache invalidation: a different
    /// value must hash differently (otherwise a node reading a String variable
    /// would serve stale output when the string changes).
    #[test]
    fn string_hash_changes_with_value() {
        fn hash_of(value: &ValueWithMetadata) -> u64 {
            let mut hasher = DefaultHasher::new();
            hash_value(value.value(), &mut hasher);
            hasher.finish()
        }
        let a =
            ValueWithMetadata::String(StringValue("a/b.png".to_owned()), StringMetadata::default());
        let b =
            ValueWithMetadata::String(StringValue("a/c.png".to_owned()), StringMetadata::default());
        assert_ne!(hash_of(&a), hash_of(&b));
    }
}
