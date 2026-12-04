use crate::{ElementRole, SimulationValue, ValueRole, ValueType, names_of};
use serde::de::IntoDeserializer;
use serde::{Deserialize, Serialize};
use utils::{Result, user_error};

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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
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

    /// The ValueType a declaration writes `name`: a user error listing the families when it is
    /// none of them and no ValueType's name.
    pub fn from_name(name: &str) -> Result<Self> {
        if let Ok(family) = name.parse() {
            return Ok(DeclaredValueType::Family(family));
        }
        let value_type = ValueType::deserialize(name.into_deserializer()).map_err(
            |_: serde::de::value::Error| {
                user_error!("`{name}` is no ValueType").fix(format!(
                    "write a ValueType's name, or one named without its dimension: {}",
                    names_of::<ValueTypeFamily>()
                ))
            },
        )?;
        Ok(DeclaredValueType::Exact(value_type))
    }
}

impl ValueRole {
    /// The ValueType a graph holds a value playing it as, in `dimension`: a force a displacement,
    /// a colour a `Color`. `None` for a role it holds none of yet. Not what a particle stores it in
    /// (`compiler::particles::role_encoding`: a position is stored as a plain vector).
    // TODO(Particles) Every role, once a graph holds what it plays.
    pub fn value_type_in(&self, dimension: Dimension) -> Option<ValueType> {
        Some(match self {
            ValueRole::Element(ElementRole::Position) => {
                ValueTypeFamily::Position.in_dimension(dimension)
            }
            ValueRole::Element(ElementRole::Velocity)
            | ValueRole::Simulation(SimulationValue::Force) => {
                ValueTypeFamily::Displacement.in_dimension(dimension)
            }
            ValueRole::Element(ElementRole::Color) => ValueType::Color,
            ValueRole::Element(ElementRole::Opacity) => ValueType::Normalized,
            ValueRole::Element(
                ElementRole::Rotation
                | ElementRole::Age
                | ElementRole::Lifetime
                | ElementRole::Size
                | ElementRole::Id,
            )
            | ValueRole::Simulation(
                SimulationValue::NormalizedAge
                | SimulationValue::BaseSize
                | SimulationValue::Scale
                | SimulationValue::Rng
                | SimulationValue::Interact,
            )
            | ValueRole::Attribute(_) => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_each_dimension_s_own() {
        let declared = DeclaredValueType::from_name("Vector").unwrap();
        assert_eq!(declared.in_dimension(Dimension::Two), ValueType::Vector2);
        assert_eq!(declared.in_dimension(Dimension::Three), ValueType::Vector3);
        let exact = DeclaredValueType::from_name("Number").unwrap();
        assert_eq!(exact.in_dimension(Dimension::Three), ValueType::Number);
        assert!(DeclaredValueType::from_name("Vec").is_err());
    }
}
