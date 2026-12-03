//! What names an entry of a library - a scene, a particle rule, a module - wherever it is named: a
//! scene's input naming the default function it places ([`crate::InputSlot::default_function`]),
//! a project naming what its copy came from. Here, beside the interface naming one, rather than
//! with the library: so the interface names it typed, parsed once where it is read. See
//! `313-Entry Ids and Packages.md`.

use std::fmt;
use strum::IntoEnumIterator;
use utils::{Error, Result, ResultExt, user_error};

/// The libraries entries are read from, each a package: what every reference to one of its
/// entries names first, `coollab::Disk`, as an import names a module.
#[derive(
    Debug,
    Clone,
    Copy,
    Hash,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
    strum::EnumIter,
    strum::IntoStaticStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Package {
    /// The library we ship, and the built-in scenes.
    Coollab,
    /// The user's own folder.
    User,
}

impl Package {
    /// What a reference names it as: `coollab`, `user`.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// The package named `name`; a user error for none.
    pub fn named(name: &str) -> Result<Self> {
        Package::iter()
            .find(|package| package.name() == name)
            .ok_or_else(|| {
                user_error!("no package is named `{name}`")
                    .fix("name `coollab` for a shipped entry, `user` for one of your library's")
            })
    }
}

/// Identifies an entry of a library: its package, and its id there - the one it declares, else
/// its file's name without the extension; a built-in scene's id; a module's path under `Modules/`
/// (`noise::value`). Written, and saved in projects, as `coollab::Disk`.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct LibraryEntryId {
    pub package: Package,
    pub id: String,
}

impl fmt::Display for LibraryEntryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}::{}", self.package.name(), self.id)
    }
}

impl std::str::FromStr for LibraryEntryId {
    type Err = Error;

    /// Split on its first `::`: its package, then its id, whose `::`-separated segments are each
    /// non-blank (`coollab::noise::value`, a nested module). A user error for one naming no
    /// package, an unknown one, or no id.
    fn from_str(reference: &str) -> Result<Self> {
        let Some((package, id)) = reference.split_once("::") else {
            return Err(user_error!("`{reference}` names no package").fix(format!(
                "name the entry with its package: `coollab::{reference}` for a shipped one, `user::{reference}` for one of your library's"
            )));
        };
        if id.split("::").any(|segment| segment.trim().is_empty()) {
            return Err(user_error!("`{reference}` names no entry of `{package}`")
                .fix(format!("name one after its package: `{package}::Disk`")));
        }
        Ok(Self {
            package: Package::named(package).with_context(|| format!("in `{reference}`"))?,
            id: id.to_owned(),
        })
    }
}

impl serde::Serialize for LibraryEntryId {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for LibraryEntryId {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let reference = String::deserialize(deserializer)?;
        reference.parse().map_err(serde::de::Error::custom)
    }
}

impl schemars::JsonSchema for LibraryEntryId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "LibraryEntryId".into()
    }

    /// What [`std::str::FromStr`] reads: a package, then segments each holding something besides
    /// spaces, none holding `::`.
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let packages: Vec<&str> = Package::iter().map(Package::name).collect();
        let segment = r"\s*(?:(?!::)\S)(?:(?!::).)*";
        let pattern = format!("^(?:{})(?:::{segment})+$", packages.join("|"));
        schemars::json_schema!({"type": "string", "pattern": pattern})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An id is written with its package, and read back; one naming no package, an unknown one,
    /// or no id, is refused.
    #[test]
    fn an_id_reads_as_it_is_written() {
        let disk: LibraryEntryId = "coollab::Disk".parse().unwrap();
        assert_eq!(disk.package, Package::Coollab);
        assert_eq!(disk.id, "Disk");
        assert_eq!(disk.to_string().parse::<LibraryEntryId>().unwrap(), disk);
        let json = serde_json::to_string(&disk).unwrap();
        assert_eq!(serde_json::from_str::<LibraryEntryId>(&json).unwrap(), disk);
        let nested: LibraryEntryId = "user::noise::value".parse().unwrap();
        assert_eq!(nested.package, Package::User);
        assert_eq!(nested.id, "noise::value");
        for refused in [
            "Disk",
            "nope::Disk",
            "coollab::",
            "user::",
            "coollab::noise::",
            "coollab:: ::value",
        ] {
            assert!(refused.parse::<LibraryEntryId>().is_err(), "{refused}");
        }
    }
}
