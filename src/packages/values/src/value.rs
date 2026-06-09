// See `53-Variable System Refactor.md`, `58-MIDI Controller.md` and `85-IrGraph and OpList.md`
use crate::val_bool::*;
use crate::val_color::*;
use crate::val_date::*;
use crate::val_enum::*;
use crate::val_event::*;
use crate::val_float::*;
use crate::val_frame_index::*;
use crate::val_int::*;
use crate::val_path::*;
use crate::val_string::*;
use crate::val_time::*;
use crate::val_vec2::*;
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
            Enum => EnumValue, EnumMetadata;
            Bool => BoolValue, BoolMetadata;
            Event => EventValue, EventMetadata;
            Vec2 => Vec2Value, Vec2Metadata;
            Vec4 => Vec4Value, Vec4Metadata;
            Color => ColorValue, ColorMetadata;
            Date => DateValue, DateMetadata;
            Time => TimeValue, TimeMetadata;
            FrameIndex => FrameIndexValue, FrameIndexMetadata;
            String => StringValue, StringMetadata;
            Path => PathValue, PathMetadata;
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

impl ValueWithMetadata {
    /// Feed the value (not metadata) into `hasher` for cache invalidation in
    /// `RuntimeNode::version()`. This is the only way to hash a value, and it
    /// requires the metadata: an `Enum` must hash to its *underlying int* (so
    /// editing the value list invalidates caches), which a bare `Value` /
    /// `ValueRef` can't do - hence there is deliberately no hash on those.
    pub fn hash_value(&self, hasher: &mut dyn Hasher) {
        match self {
            Self::Enum(value, meta) => hasher.write(bytemuck::bytes_of(&value.as_int(meta))),
            Self::Float(value, _) => hasher.write(bytemuck::bytes_of(&value.0)),
            Self::Int(value, _) => hasher.write(bytemuck::bytes_of(&value.0)),
            Self::Bool(value, _) => hasher.write_u8(value.0 as u8),
            Self::Event(value, _) => hasher.write_u8(value.triggered() as u8),
            Self::Vec2(value, _) => hasher.write(bytemuck::bytes_of(&value.0)),
            Self::Vec4(value, _) => hasher.write(bytemuck::bytes_of(&value.0)),
            Self::Color(value, _) => hasher.write(bytemuck::bytes_of(value)),
            Self::Date(value, _) => hasher.write(bytemuck::bytes_of(&value.0)),
            Self::Time(value, _) => {
                hasher.write(bytemuck::bytes_of(&value.time_in_nanoseconds_i64()))
            }
            Self::FrameIndex(value, _) => hasher.write(bytemuck::bytes_of(&value.frame_index())),
            Self::String(value, _) => hasher.write(value.0.as_bytes()),
            Self::Path(value, _) => hasher.write(value.raw().to_string_lossy().as_bytes()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::DefaultHasher;

    /// The Enum variant of `hash_value` is the only one that's NOT just
    /// "hash the raw bytes" -- it must hash the *underlying int* (via metadata),
    /// not the selection index. Otherwise editing an enum's value list
    /// wouldn't invalidate cached node outputs. The other variants are
    /// covered by the rule that `match` is exhaustive and each arm forwards
    /// to `bytes_of(...)`.
    #[test]
    fn enum_hash_uses_underlying_int_not_index() {
        fn hash(value: &ValueWithMetadata) -> u64 {
            let mut hasher = DefaultHasher::new();
            value.hash_value(&mut hasher);
            hasher.finish()
        }
        let meta_a = EnumMetadata {
            default: 0,
            identity: None,
            values: vec![EnumOption {
                as_int: 10,
                as_string: "ten".to_owned(),
            }],
        };
        let meta_b = EnumMetadata {
            default: 0,
            identity: None,
            values: vec![EnumOption {
                as_int: 999,
                as_string: "ten".to_owned(),
            }],
        };
        let a = ValueWithMetadata::Enum(EnumValue::new(0), meta_a);
        let b = ValueWithMetadata::Enum(EnumValue::new(0), meta_b);
        assert_ne!(hash(&a), hash(&b));
    }

    /// String values must participate in cache invalidation: a different
    /// value must hash differently (otherwise a node reading a String variable
    /// would serve stale output when the string changes).
    #[test]
    fn string_hash_changes_with_value() {
        fn hash(value: &ValueWithMetadata) -> u64 {
            let mut hasher = DefaultHasher::new();
            value.hash_value(&mut hasher);
            hasher.finish()
        }
        let a =
            ValueWithMetadata::String(StringValue("a/b.png".to_owned()), StringMetadata::default());
        let b =
            ValueWithMetadata::String(StringValue("a/c.png".to_owned()), StringMetadata::default());
        assert_ne!(hash(&a), hash(&b));
    }
}
