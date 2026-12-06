//! A declaration's field written once, or once per dimension: `{"2d": [0, 1], "3d": [0, 0, 1]}`.

use crate::{Dimension, PerDimension};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value as Json;

/// A field of a declaration a file may write per dimension (`default`, `identity`, `domain`,
/// `editing`, `label`, `description`): one value, which each dimension reads, or an object of
/// exactly the keys `2d` and `3d`, each dimension's. An object of any other keys is one value, so
/// an object-valued field (a `domain`, an `editing`) reads as before; one naming only `2d` or only
/// `3d` is refused. Only an input following the dimension takes one per dimension
/// (`DeclaredInput`).
#[derive(Clone, Debug, PartialEq)]
pub enum PerDimensionOr<T> {
    One(T),
    Each(PerDimension<T>),
}

const TWO: &str = "2d";
const THREE: &str = "3d";

impl<T> PerDimensionOr<T> {
    /// Its value in `dimension`.
    pub fn get(&self, dimension: Dimension) -> &T {
        match self {
            PerDimensionOr::One(one) => one,
            PerDimensionOr::Each(each) => &each[dimension],
        }
    }

    /// Whether it is written per dimension.
    pub fn is_per_dimension(&self) -> bool {
        matches!(self, PerDimensionOr::Each(_))
    }
}

impl<T: Default> Default for PerDimensionOr<T> {
    fn default() -> Self {
        PerDimensionOr::One(T::default())
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for PerDimensionOr<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let written = Json::deserialize(deserializer)?;
        let read = |json: Json| T::deserialize(json).map_err(D::Error::custom);
        let Json::Object(object) = &written else {
            return read(written).map(PerDimensionOr::One);
        };
        let names_a_dimension = |key: &String| key == TWO || key == THREE;
        if object.is_empty() || !object.keys().all(names_a_dimension) {
            return read(written).map(PerDimensionOr::One);
        }
        let (Some(two), Some(three)) = (object.get(TWO), object.get(THREE)) else {
            return Err(D::Error::custom(
                "a value per dimension names both `2d` and `3d`, as `{\"2d\": [0, 1], \"3d\": [0, 0, 1]}`",
            ));
        };
        Ok(PerDimensionOr::Each(PerDimension {
            two: read(two.clone())?,
            three: read(three.clone())?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Domain, EditingSpec};
    use serde_json::json;

    fn read<T: DeserializeOwned>(json: Json) -> Result<PerDimensionOr<T>, serde_json::Error> {
        serde_json::from_value(json)
    }

    #[test]
    fn a_value_per_dimension_is_read_into_each() {
        let default: PerDimensionOr<Json> = read(json!({"2d": [0, 1], "3d": [0, 0, 1]})).unwrap();
        assert_eq!(default.get(Dimension::Two), &json!([0, 1]));
        assert_eq!(default.get(Dimension::Three), &json!([0, 0, 1]));
        let one: PerDimensionOr<Json> = read(json!([0, 1])).unwrap();
        assert_eq!(one.get(Dimension::Three), &json!([0, 1]));
    }

    #[test]
    fn a_domain_may_be_written_per_dimension() {
        let domain: PerDimensionOr<Domain> = read(json!({
            "2d": {"min": {"Inclusive": 0}, "max": "Unbounded"},
            "3d": {"min": {"Inclusive": 1}, "max": "Unbounded"},
        }))
        .unwrap();
        assert!(domain.is_per_dimension());
        assert_ne!(domain.get(Dimension::Two), domain.get(Dimension::Three));
    }

    #[test]
    fn a_value_per_dimension_names_both() {
        assert!(read::<Json>(json!({"2d": [0, 1]})).is_err());
        assert!(read::<Json>(json!({"3d": [0, 0, 1]})).is_err());
    }

    /// An object-valued field is one value: its keys are no dimension.
    #[test]
    fn an_object_of_other_keys_is_one_value() {
        let editing: PerDimensionOr<EditingSpec> =
            read(json!({"soft_range": {"min": 0, "max": 1}})).unwrap();
        assert!(!editing.is_per_dimension());
        let default: PerDimensionOr<Json> =
            read(json!({"function": "coollab::Disk"})).unwrap();
        assert!(!default.is_per_dimension());
    }
}
