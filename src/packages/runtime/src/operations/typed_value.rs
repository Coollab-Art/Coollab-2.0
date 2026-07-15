//! Maps each concrete `Value` kind to its compile-time pin data type, so a typed
//! `Constant` source can infer its `OutputPin<DataType>` from the value it holds
//! (e.g. a `PathValue` produces `OutputPin<dtype::Path>`). Enums map from the
//! concrete Rust enum instead (`InterpolationFilter` produces
//! `OutputPin<dtype::Enum<InterpolationFilter>>`) - a bare `EnumValue` has
//! erased which enum it is. See `94-Typed Node Creation.md` and
//! `124-Typed Enum Pins.md`.

use super::pin::{WithDataType, dtype};
use crate::operations::interpolation_filter::InterpolationFilter;
use crate::operations::resize::ResizePlacement;
use values::prelude::*;

/// A concrete value type whose pin data type is known at compile time. Lets
/// `IrnConstant<V>` produce a typed output without the caller naming the
/// data type.
pub trait TypedValue {
    type DataType: WithDataType;
    fn into_value(self) -> Value;
}

macro_rules! impl_typed_value_for {
    // `EnumValue` has already erased *which* Rust enum it came from, so it
    // can't pick a `dtype::Enum<E>`; the concrete Rust enums implement
    // `TypedValue` below instead.
    (Enum => $value:ty, $meta:ty) => {};
    ($variant:ident => $value:ty, $meta:ty) => {
        impl TypedValue for $value {
            type DataType = dtype::$variant;
            fn into_value(self) -> Value {
                Value::$variant(self)
            }
        }
    };
}

macro_rules! impl_typed_value {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        $( impl_typed_value_for!($variant => $value, $meta); )*
    };
}
values::for_each_value_variant!(impl_typed_value);

/// `TypedValue` for a concrete Rust enum: the marker is `dtype::Enum<Self>`,
/// and the value erases to a label-only `Value::Enum`. Per enum rather than a
/// blanket `impl<E: EnumValueBridge>`, which would coherence-conflict with the
/// per-`Value`-type impls above (no negative impls on stable). Add new Rust
/// enums to the single invocation below. See `124-Typed Enum Pins.md`.
macro_rules! impl_enum_typed_value {
    ($($enum_type:ty),* $(,)?) => { $(
        impl TypedValue for $enum_type {
            type DataType = dtype::Enum<$enum_type>;
            fn into_value(self) -> Value {
                self.to_value()
            }
        }
    )* };
}
impl_enum_typed_value!(InterpolationFilter, ResizePlacement);
