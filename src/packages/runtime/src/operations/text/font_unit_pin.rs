use crate::prelude::*;
use values::prelude::{EnumValueBridge, FontUnit, Value, ValueMetadata};

/// Pin data-type marker for [`FontUnit`], plus the impls `#[derive(EnumDataType)]`
/// would have emitted. Hand-written for the one reason that derive cannot serve:
/// it generates `::runtime::` paths at the enum's *definition* site, and
/// `FontUnit` is defined in `values`, which cannot depend on `runtime`. Keep this
/// in step with `runtime_derive`'s `EnumDataType` if that changes.
/// See `164-Text Rendering as IR Nodes.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyFontUnit;

impl WithDataType for DtyFontUnit {
    fn data_type() -> DataType {
        DataType::Enum
    }
}

impl PinKind for DtyFontUnit {
    type Stored = ();
    fn data_type_of(_: &()) -> DataType {
        DataType::Enum
    }
    fn default_metadata(_: &()) -> Option<ValueMetadata> {
        FontUnit::dropdown_metadata().map(ValueMetadata::Enum)
    }
}

impl TypedValue for FontUnit {
    type DataType = DtyFontUnit;
    fn into_value(self) -> Value {
        FontUnit::to_value(self)
    }
}
