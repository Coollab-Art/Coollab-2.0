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
    strum::EnumString,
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
    #[expect(
        clippy::map_err_ignore,
        reason = "strum's error says only that no variant matched, which ours says with the names"
    )]
    pub fn named(name: &str) -> Result<Self> {
        name.parse().map_err(|_| {
            user_error!("no package is named `{name}`")
                .fix("name `coollab` for a shipped entry, `user` for one of your library's")
        })
    }
}

/// What a package knows an entry by, `Disk` for `coollab::Disk`: the `id` its metadata declares,
/// else its file's name without the extension; a built-in scene's id; one segment of a nested
/// module's path. Neither blank nor holding the `::` that separates a package from its entries.
#[derive(
    Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String", into = "String")]
pub struct EntryId(String);

impl EntryId {
    /// A user error unless `id` can identify an entry of a package.
    pub fn new(id: impl Into<String>) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() || id.contains("::") {
            return Err(user_error!("`{id}` cannot be the id of an entry")
                .fix("give it an id of its own, without `::`: `Disk`, `Soft Blur`"));
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What [`Self::new`] takes: something besides spaces, and no `::`.
    const PATTERN: &str = r"\s*(?:(?!::)\S)(?:(?!::).)*";
}

impl TryFrom<String> for EntryId {
    type Error = Error;

    fn try_from(id: String) -> Result<Self> {
        Self::new(id)
    }
}

impl From<EntryId> for String {
    fn from(id: EntryId) -> String {
        id.0
    }
}

impl fmt::Display for EntryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl schemars::JsonSchema for EntryId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "EntryId".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let pattern = format!("^{}$", EntryId::PATTERN);
        schemars::json_schema!({"type": "string", "pattern": pattern})
    }
}

/// Identifies an entry of a library: its package, and its id there - a nested module's path
/// under `Modules/`, several ids (`noise::value`). Written, and saved in projects, as
/// `coollab::Disk`.
#[derive(
    Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String", into = "String")]
pub struct LibraryEntryId {
    pub package: Package,
    /// Never empty.
    path: Vec<EntryId>,
}

impl LibraryEntryId {
    pub fn new(package: Package, id: EntryId) -> Self {
        Self {
            package,
            path: vec![id],
        }
    }

    /// The entry `id` of the package `coollab`, the shipped library's or a built-in scene.
    pub fn coollab(id: EntryId) -> Self {
        Self::new(Package::Coollab, id)
    }

    /// The module at `path` under `package`'s `Modules/` folder; `None` for an empty path.
    pub fn of_module(package: Package, path: Vec<EntryId>) -> Option<Self> {
        (!path.is_empty()).then_some(Self { package, path })
    }

    /// Its id in its package, each segment of a nested module's path.
    pub fn path(&self) -> &[EntryId] {
        &self.path
    }
}

impl fmt::Display for LibraryEntryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.package.name())?;
        for id in &self.path {
            write!(formatter, "::{id}")?;
        }
        Ok(())
    }
}

impl std::str::FromStr for LibraryEntryId {
    type Err = Error;

    /// Split on its first `::`: its package, then its `::`-separated ids (`coollab::noise::value`,
    /// a nested module). A user error for one naming no package, an unknown one, or no id.
    fn from_str(reference: &str) -> Result<Self> {
        let Some((package, path)) = reference.split_once("::") else {
            return Err(user_error!("`{reference}` names no package").fix(format!(
                "name the entry with its package: `coollab::{reference}` for a shipped one, `user::{reference}` for one of your library's"
            )));
        };
        let path = (path.split("::"))
            .map(EntryId::new)
            .collect::<Result<Vec<_>>>()
            .with_context(|| format!("in `{reference}`"))?;
        Ok(Self {
            package: Package::named(package).with_context(|| format!("in `{reference}`"))?,
            path,
        })
    }
}

impl TryFrom<String> for LibraryEntryId {
    type Error = Error;

    fn try_from(reference: String) -> Result<Self> {
        reference.parse()
    }
}

impl From<LibraryEntryId> for String {
    fn from(id: LibraryEntryId) -> String {
        id.to_string()
    }
}

impl schemars::JsonSchema for LibraryEntryId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "LibraryEntryId".into()
    }

    /// What [`std::str::FromStr`] reads: a package, then ids, each after a `::`.
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let packages: Vec<&str> = Package::iter().map(Package::name).collect();
        let pattern = format!("^(?:{})(?:::{})+$", packages.join("|"), EntryId::PATTERN);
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
        assert_eq!(disk, LibraryEntryId::coollab(EntryId::new("Disk").unwrap()));
        assert_eq!(disk.to_string().parse::<LibraryEntryId>().unwrap(), disk);
        let json = serde_json::to_string(&disk).unwrap();
        assert_eq!(serde_json::from_str::<LibraryEntryId>(&json).unwrap(), disk);
        let nested: LibraryEntryId = "user::noise::value".parse().unwrap();
        assert_eq!(nested.package, Package::User);
        assert_eq!(nested.path().len(), 2);
        assert_eq!(nested.to_string(), "user::noise::value");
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

    /// An entry's own id is one segment: blank, or holding `::`, it is refused, from json too.
    #[test]
    fn an_entry_id_holds_no_separator() {
        assert!(EntryId::new("Soft Blur").is_ok());
        for refused in ["", "  ", "coollab::Disk", "a::b"] {
            assert!(EntryId::new(refused).is_err(), "{refused:?}");
        }
        assert!(serde_json::from_str::<EntryId>("\"coollab::Logo\"").is_err());
    }
}
