//! A declaration's field written once, or once per dimension: `{"2d": [0, 1], "3d": [0, 0, 1]}`.

use crate::{ByDimension, PerDimension};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value as Json;

const TWO: &str = "2d";
const THREE: &str = "3d";

/// A field of a declaration a file may write per dimension (`default`, `identity`, `domain`,
/// `editing`, `label`, `description`), for `#[serde(deserialize_with)]`: one value, the same in
/// both dimensions, or an object of exactly the keys `2d` and `3d`, each dimension's. An object of
/// any other keys is one value, so an object-valued field (a `domain`, an `editing`) is read as
/// one; one naming only `2d` or only `3d` is refused. Only a slot following the dimension takes
/// one per dimension, which its reader verifies.
pub fn read_by_dimension<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    deserializer: D,
) -> Result<ByDimension<T>, D::Error> {
    let written = Json::deserialize(deserializer)?;
    let read = |json: Json| T::deserialize(json).map_err(D::Error::custom);
    let Json::Object(object) = &written else {
        return read(written).map(ByDimension::Same);
    };
    let names_a_dimension = |key: &String| key == TWO || key == THREE;
    if object.is_empty() || !object.keys().all(names_a_dimension) {
        return read(written).map(ByDimension::Same);
    }
    let (Some(two), Some(three)) = (object.get(TWO), object.get(THREE)) else {
        return Err(D::Error::custom(
            "a value per dimension names both `2d` and `3d`, as `{\"2d\": [0, 1], \"3d\": [0, 0, 1]}`",
        ));
    };
    Ok(ByDimension::Each(PerDimension {
        two: read(two.clone())?,
        three: read(three.clone())?,
    }))
}

/// [`read_by_dimension`] for an optional field, `None` where `#[serde(default)]` finds it absent.
pub fn read_optional_by_dimension<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    deserializer: D,
) -> Result<Option<ByDimension<T>>, D::Error> {
    read_by_dimension(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dimension, Domain, EditingSpec};
    use serde_json::json;

    fn read<T: DeserializeOwned>(json: Json) -> Result<ByDimension<T>, serde_json::Error> {
        read_by_dimension(json)
    }

    #[test]
    fn a_value_per_dimension_is_read_into_each() {
        let default: ByDimension<Json> = read(json!({"2d": [0, 1], "3d": [0, 0, 1]})).unwrap();
        assert_eq!(default.get(Dimension::Two), &json!([0, 1]));
        assert_eq!(default.get(Dimension::Three), &json!([0, 0, 1]));
        let one: ByDimension<Json> = read(json!([0, 1])).unwrap();
        assert_eq!(one.get(Dimension::Three), &json!([0, 1]));
    }

    #[test]
    fn a_domain_may_be_written_per_dimension() {
        let domain: ByDimension<Domain> = read(json!({
            "2d": {"min": {"Inclusive": 0}, "max": "Unbounded"},
            "3d": {"min": {"Inclusive": 1}, "max": "Unbounded"},
        }))
        .unwrap();
        assert!(domain.follows_dimension());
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
        let editing: ByDimension<EditingSpec> =
            read(json!({"soft_range": {"min": 0, "max": 1}})).unwrap();
        assert!(!editing.follows_dimension());
        let default: ByDimension<Json> = read(json!({"function": "coollab::Disk"})).unwrap();
        assert!(!default.follows_dimension());
    }
}
