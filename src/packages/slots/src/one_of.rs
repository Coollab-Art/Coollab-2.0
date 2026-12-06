//! Reading a name a file writes for one of a closed set, and the shape of a key holding a name or
//! an object, both erring as a user can act on.

use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt::{self, Display};
use std::marker::PhantomData;
use std::str::FromStr;
use strum::IntoEnumIterator;
use utils::{Result, user_error};

/// Every name of `T`, each between backticks, separated by commas.
pub fn names_of<T: IntoEnumIterator + Display>() -> String {
    (T::iter())
        .map(|value| format!("`{value}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The `T` written `name`: a user error saying it is no `what` (`"simulation role"`) and listing
/// every name otherwise.
#[expect(
    clippy::map_err_ignore,
    reason = "the parse error says only that no variant matched, which ours says with the names"
)]
pub fn parse_one_of<T: IntoEnumIterator + Display + FromStr>(name: &str, what: &str) -> Result<T> {
    name.parse().map_err(|_| {
        user_error!("`{name}` is no {what}").fix(format!("write one of {}", names_of::<T>()))
    })
}

/// A key a file writes either as a name or as an object, told apart by its kind rather than by
/// trying each (`serde(untagged)`), so a malformed object says what is wrong with it.
#[derive(Clone, Debug)]
pub enum NameOrObject<Object> {
    Name(String),
    Object(Object),
}

impl<'de, Object: Deserialize<'de>> Deserialize<'de> for NameOrObject<Object> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(NameOrObjectVisitor(PhantomData))
    }
}

struct NameOrObjectVisitor<Object>(PhantomData<Object>);

impl<'de, Object: Deserialize<'de>> Visitor<'de> for NameOrObjectVisitor<Object> {
    type Value = NameOrObject<Object>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a name or an object")
    }

    fn visit_str<E: serde::de::Error>(self, name: &str) -> std::result::Result<Self::Value, E> {
        Ok(NameOrObject::Name(name.to_owned()))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Self::Value, A::Error> {
        Object::deserialize(MapAccessDeserializer::new(map)).map(NameOrObject::Object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SimulationRole;

    #[test]
    fn a_name_none_of_them_is_refused() {
        assert_eq!(
            parse_one_of::<SimulationRole>("force", "simulation role").unwrap(),
            SimulationRole::Force
        );
        assert!(parse_one_of::<SimulationRole>("forse", "simulation role").is_err());
    }

    #[derive(Deserialize, Debug, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Object {
        key: u32,
    }

    #[test]
    fn a_name_or_an_object_is_told_by_its_kind() {
        let read = |json: &str| serde_json::from_str::<NameOrObject<Object>>(json);
        assert!(matches!(read(r#""name""#).unwrap(), NameOrObject::Name(name) if name == "name"));
        assert!(matches!(
            read(r#"{"key": 1}"#).unwrap(),
            NameOrObject::Object(Object { key: 1 })
        ));
        let error = read(r#"{"kye": 1}"#).unwrap_err().to_string();
        assert!(error.contains("kye"), "{error}");
        assert!(read("1").is_err());
    }
}
