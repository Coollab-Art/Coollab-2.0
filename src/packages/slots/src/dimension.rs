use crate::ValueType;
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;
use utils::{Error, Result, ResultExt};

/// The space a simulation lives in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    Two,
    Three,
}

impl Dimension {
    /// What a user calls it: "2D", "3D".
    pub fn label(self) -> &'static str {
        match self {
            Dimension::Two => "2D",
            Dimension::Three => "3D",
        }
    }
}

/// A ValueType a declaration names without its dimension, which each dimension reads as its own.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, strum::EnumIter, strum::Display, strum::EnumString,
)]
pub enum ValueTypeFamily {
    Direction,
    Vector,
    Position,
    Displacement,
}

impl ValueTypeFamily {
    pub fn in_dimension(self, dimension: Dimension) -> ValueType {
        let (two, three) = match self {
            ValueTypeFamily::Direction => (ValueType::Direction2D, ValueType::Direction3D),
            ValueTypeFamily::Vector => (ValueType::Vector2, ValueType::Vector3),
            ValueTypeFamily::Position => (ValueType::Position2D, ValueType::Position3D),
            // TODO(Slots) a 3D displacement, once a ValueType holds one.
            ValueTypeFamily::Displacement => (ValueType::Displacement2D, ValueType::Vector3),
        };
        match dimension {
            Dimension::Two => two,
            Dimension::Three => three,
        }
    }
}

/// A ValueType as a declaration names it: one of a dimension (`"Direction2D"`), or a family
/// (`"Direction"`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Deserialize)]
#[serde(try_from = "String")]
pub enum DeclaredValueType {
    Exact(ValueType),
    Family(ValueTypeFamily),
}

impl DeclaredValueType {
    pub fn in_dimension(self, dimension: Dimension) -> ValueType {
        match self {
            DeclaredValueType::Exact(value_type) => value_type,
            DeclaredValueType::Family(family) => family.in_dimension(dimension),
        }
    }
}

impl TryFrom<String> for DeclaredValueType {
    type Error = Error;
    fn try_from(name: String) -> Result<Self> {
        if let Ok(family) = name.parse() {
            return Ok(DeclaredValueType::Family(family));
        }
        let families: Vec<String> = ValueTypeFamily::iter()
            .map(|family| family.to_string())
            .collect();
        let value_type = serde_json::from_value(serde_json::Value::from(name)).fix(format!(
            "write a ValueType's name, or one named without its dimension: {}",
            families.join(", ")
        ))?;
        Ok(DeclaredValueType::Exact(value_type))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_each_dimension_s_own() {
        let declared: DeclaredValueType = serde_json::from_str(r#""Vector""#).unwrap();
        assert_eq!(declared.in_dimension(Dimension::Two), ValueType::Vector2);
        assert_eq!(declared.in_dimension(Dimension::Three), ValueType::Vector3);
        let exact: DeclaredValueType = serde_json::from_str(r#""Number""#).unwrap();
        assert_eq!(exact.in_dimension(Dimension::Three), ValueType::Number);
        assert!(serde_json::from_str::<DeclaredValueType>(r#""Vec""#).is_err());
    }
}
