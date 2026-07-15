//! Maps each concrete `Value` kind to its compile-time pin data type, so a typed
//! `Constant` source can infer its `OutputPin<DataType>` from the value it holds
//! (e.g. a `PathValue` produces `OutputPin<dtype::Path>`). A registered Rust
//! enum maps to its own marker (`InterpolationFilter` produces
//! `OutputPin<dtype::InterpolationFilter>`), while a bare `EnumValue` - which
//! has erased which enum it is - maps to the erased `dtype::Enum`. See
//! `94-Typed Node Creation.md` and `124-Typed Enum Pins.md`.

use super::pin::{dtype, for_each_rust_enum_dtype, WithDataType};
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

macro_rules! impl_typed_value {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        $(
            impl TypedValue for $value {
                type DataType = dtype::$variant;
                fn into_value(self) -> Value {
                    Value::$variant(self)
                }
            }
        )*
    };
}
values::for_each_value_variant!(impl_typed_value);

/// `TypedValue` for a registered Rust enum: the marker is its own
/// (`dtype::ResizePlacement`), and the value erases to a label-only
/// `Value::Enum`. Per enum rather than a blanket `impl<E: EnumValueBridge>`,
/// which would coherence-conflict with the per-`Value`-type impls above (no
/// negative impls on stable). See `124-Typed Enum Pins.md`.
macro_rules! impl_enum_typed_value {
    ($($enum_type:ident),* $(,)?) => { $(
        impl TypedValue for $enum_type {
            type DataType = dtype::$enum_type;
            fn into_value(self) -> Value {
                self.to_value()
            }
        }
    )* };
}
for_each_rust_enum_dtype!(impl_enum_typed_value);
