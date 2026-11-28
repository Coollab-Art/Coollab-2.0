use crate::prelude::*;
use slots::EditingSpec;
use slots::prelude::{EnumValueBridge, FontUnit, Value};

/// Pin data-type marker for [`FontUnit`], plus the impls `#[derive(EnumDataType)]`
/// would have emitted. Hand-written for the one reason that derive cannot serve:
/// it generates `::runtime::` paths at the enum's *definition* site, and
/// `FontUnit` is defined in `slots`, which cannot depend on `runtime`. Keep this
/// in step with `runtime_derive`'s `EnumDataType` if that changes.
/// See `164-Text Rendering as IR Nodes.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyFontUnit;

impl WithDataType for DtyFontUnit {
    fn data_type() -> DataType {
        DataType::ENUM
    }
}

impl PinKind for DtyFontUnit {
    type Stored = ();
    type Declaration = WidthOnly;
    fn data_type_of(_: &()) -> DataType {
        DataType::ENUM
    }
    fn editable_default(_: &()) -> Option<(Value, EditingSpec)> {
        Some((FontUnit::default_value()?, FontUnit::editing_spec()))
    }
}

impl TypedValue for FontUnit {
    type DataType = DtyFontUnit;
    fn into_value(self) -> Value {
        FontUnit::to_value(self)
    }
}
