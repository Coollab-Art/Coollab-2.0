use crate::prelude::*;
use slots::prelude::{EnumValueBridge, Value};
use slots::{EditingSpec, ParticleShape};

/// Pin data-type marker for [`ParticleShape`], plus the impls `#[derive(EnumDataType)]` would
/// have emitted. Hand-written for the one reason that derive cannot serve: it generates
/// `::runtime::` paths at the enum's *definition* site, and `ParticleShape` is defined in
/// `slots`, beside the role it is the type of, which cannot depend on `runtime`. Keep this in
/// step with `runtime_derive`'s `EnumDataType` if that changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DtyParticleShape;

impl WithDataType for DtyParticleShape {
    fn data_type() -> DataType {
        DataType::ENUM
    }
}

impl PinKind for DtyParticleShape {
    type Stored = ();
    fn data_type_of(_: &()) -> DataType {
        DataType::ENUM
    }
    fn editable_default(_: &()) -> Option<(Value, EditingSpec)> {
        Some((
            ParticleShape::default_value()?,
            ParticleShape::editing_spec(),
        ))
    }
}

impl TypedValue for ParticleShape {
    type DataType = DtyParticleShape;
    fn into_value(self) -> Value {
        ParticleShape::to_value(self)
    }
}
