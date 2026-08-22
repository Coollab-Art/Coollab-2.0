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
    const DATA_TYPE: DataType = DataType::Enum;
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

/// The unit a pin carries, for an op resolving one.
pub fn resolve_font_unit(ctx: &GpuContext, pin: &InputPin<DtyFontUnit>) -> Result<FontUnit> {
    let value = ctx.resolve_value(pin.from)?;
    FontUnit::from_value(&value)
        .map_err(|reason| format!("a font-unit pin resolved to {value:?}, which {reason}").into())
}
