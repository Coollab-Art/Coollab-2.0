//! Maps each concrete `Value` kind to its compile-time pin data type, so a typed
//! `Constant` source can infer its `OutputPin<DataType>` from the value it holds
//! (e.g. a `PathValue` produces `OutputPin<data_type::Path>`). See
//! `94-Typed Node Creation.md`.

use super::pin::{data_type, WithDataType};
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
                type DataType = data_type::$variant;
                fn into_value(self) -> Value {
                    Value::$variant(self)
                }
            }
        )*
    };
}
values::for_each_value_variant!(impl_typed_value);
