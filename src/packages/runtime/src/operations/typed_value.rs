//! Maps each concrete `Value` kind to its compile-time pin data type, so a typed
//! `Constant` source can infer its `OutputPin<DataType>` from the value it holds
//! (e.g. a `PathValue` produces `OutputPin<DtyPath>`). A registered Rust enum
//! maps to its own marker (`InterpolationFilter` produces
//! `OutputPin<DtyInterpolationFilter>`, via `#[derive(EnumDataType)]`), while a
//! bare `EnumValue` - which has erased which enum it is - maps to the erased
//! `DtyEnum`. See `94-Typed Node Creation.md` and `124-Typed Enum Pins.md`.

use crate::operations::pin::WithDataType;
use values::prelude::*;

/// A concrete value type whose pin data type is known at compile time. Lets
/// `DtnConstant<V>` produce a typed output without the caller naming the
/// data type.
pub trait TypedValue: Send + Sync {
    type DataType: WithDataType;
    fn into_value(self) -> Value;
}

macro_rules! impl_typed_value {
    ($($variant:ident => $value:ty, $meta:ty;)*) => { pastey::paste! {
        $(
            impl TypedValue for $value {
                type DataType = super::pin::[<Dty $variant>];
                fn into_value(self) -> Value {
                    Value::$variant(self)
                }
            }
        )*
    } };
}
values::for_each_value_variant!(impl_typed_value);
