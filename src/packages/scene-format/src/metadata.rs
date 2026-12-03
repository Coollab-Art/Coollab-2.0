use crate::FileFormat;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// The extension of a sidecar: `blur.fs.clbmeta` describes `blur.fs`.
pub const SIDECAR_EXTENSION: &str = "clbmeta";

/// What tells the user what an entry is for, and where to find it, without
/// changing what it is: never part of its version (`288-Entry Metadata.md`).
/// Also the id a library knows it by, which a project keeps none of: what
/// identifies its copy is its origin.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct EntryMetadata {
    /// What its package knows it by, `Disk` for `coollab::Disk`, in place of its file's name
    /// without the extension: declaring it keeps every reference to it working once its file is
    /// renamed or moved.
    #[serde(default, deserialize_with = "deserialize_entry_id")]
    pub id: Option<String>,
    /// What the menus show it as, in place of its file's name without the extension.
    #[serde(default)]
    pub name: Option<String>,
    /// The group boxes of the nodes menu it sits in.
    #[serde(default)]
    pub categories: BTreeSet<String>,
    /// Words a search finds it by besides its name: "plus" for Add.
    #[serde(default)]
    pub keywords: BTreeSet<String>,
    /// Markdown, shown on hovering the entry.
    pub description: Option<String>,
}

impl EntryMetadata {
    /// Its sets joined with `sidecar`'s; the sidecar's id, name and description win.
    pub fn merged_with(&self, sidecar: Option<&EntryMetadata>) -> EntryMetadata {
        let Some(sidecar) = sidecar else {
            return self.clone();
        };
        EntryMetadata {
            id: sidecar.id.clone().or_else(|| self.id.clone()),
            name: sidecar.name.clone().or_else(|| self.name.clone()),
            categories: &self.categories | &sidecar.categories,
            keywords: &self.keywords | &sidecar.keywords,
            description: sidecar
                .description
                .clone()
                .or_else(|| self.description.clone()),
        }
    }
}

/// Where the sidecar of the entry file at `entry` is.
pub fn sidecar_path_of(entry: &Path) -> Result<PathBuf> {
    let mut name = entry
        .file_name()
        .with_internal_context(|| format!("'{}' has no name", entry.display()))?
        .to_owned();
    name.push(".");
    name.push(SIDECAR_EXTENSION);
    Ok(entry.with_file_name(name))
}

/// The entry file the sidecar at `path` describes; `None` when `path` is no
/// sidecar.
pub fn entry_of_sidecar(path: &Path) -> Option<PathBuf> {
    match utils::extension_lowercase(path)?.as_str() {
        SIDECAR_EXTENSION => Some(path.with_extension("")),
        _ => None,
    }
}

/// What the file at `entry` says of `source`, the entry it holds, merged
/// with the sidecar beside it.
pub fn metadata_of_file(source: &impl FileFormat, entry: &Path) -> Result<EntryMetadata> {
    Ok(source
        .declared_metadata()?
        .merged_with(read_sidecar_of(entry)?.as_ref()))
}

/// The sidecar of the entry file at `entry`; `None` when it has none.
// TODO(Web) a browser build gets a sidecar from wherever it gets the library
// from, not from disk.
#[cfg_attr(
    target_arch = "wasm32",
    expect(
        clippy::disallowed_methods,
        reason = "reading from disk is the TODO(Web) above"
    )
)]
pub fn read_sidecar_of(entry: &Path) -> Result<Option<EntryMetadata>> {
    let sidecar = sidecar_path_of(entry)?;
    let text = match std::fs::read_to_string(&sidecar) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Error::from(error))
                .with_context(|| format!("could not read '{}'", sidecar.display()));
        }
    };
    let metadata = json5::from_str(utils::without_bom(&text))
        .with_context(|| format!("reading the metadata file '{}'", sidecar.display()))
        .fix("its keys are `id`, `name`, `categories`, `keywords` and `description`")?;
    Ok(Some(metadata))
}

/// Errs unless `id` can identify an entry of a package: neither blank nor holding the `::` that
/// separates a package from its entry's id (`coollab::Disk`).
pub fn verify_entry_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.contains("::") {
        return Err(user_error!("`{id}` cannot be the id of an entry")
            .fix("give it an id of its own, without `::`: `Disk`, `Soft Blur`"));
    }
    Ok(())
}

/// The package and the entry's id `reference` names, as every reference to an entry names it, in
/// full: `coollab::Disk`. A user error for one naming no package.
pub fn split_entry_reference(reference: &str) -> Result<(&str, &str)> {
    let Some((package, id)) = reference.split_once("::") else {
        return Err(user_error!("`{reference}` names no package").fix(format!(
            "name the entry with its package: `coollab::{reference}` for a shipped one, `user::{reference}` for one of your library"
        )));
    };
    verify_entry_id(id).with_context(|| format!("in `{reference}`"))?;
    Ok((package, id))
}

/// An `id` key, refused where it cannot identify an entry ([`verify_entry_id`]).
fn deserialize_entry_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    let id = Option::<String>::deserialize(deserializer)?;
    if let Some(id) = &id {
        verify_entry_id(id).map_err(serde::de::Error::custom)?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn merging_joins_the_sets_and_the_sidecar_s_description_wins() {
        let declared = EntryMetadata {
            categories: strings(&["Blur", "Stylize"]),
            keywords: strings(&["soft"]),
            description: Some("declared".to_owned()),
            ..EntryMetadata::default()
        };
        let sidecar = EntryMetadata {
            categories: strings(&["Stylize", "Mine"]),
            keywords: BTreeSet::new(),
            description: Some("sidecar".to_owned()),
            ..EntryMetadata::default()
        };
        let merged = declared.merged_with(Some(&sidecar));
        assert_eq!(merged.categories, strings(&["Blur", "Stylize", "Mine"]));
        assert_eq!(merged.keywords, strings(&["soft"]));
        assert_eq!(merged.description.as_deref(), Some("sidecar"));

        let without_description = EntryMetadata::default();
        assert_eq!(
            declared.merged_with(Some(&without_description)).description,
            declared.description
        );
    }

    #[test]
    fn a_sidecar_names_the_file_it_describes() {
        let entry = Path::new("library/blur.fs");
        let sidecar = sidecar_path_of(entry).unwrap();
        assert_eq!(sidecar, Path::new("library/blur.fs.clbmeta"));
        assert_eq!(entry_of_sidecar(&sidecar).as_deref(), Some(entry));
        assert_eq!(entry_of_sidecar(entry), None);
    }

    #[test]
    fn a_sidecar_is_read_and_a_missing_one_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let entry = folder.path().join("logo.png");
        assert_eq!(read_sidecar_of(&entry).unwrap(), None);
        std::fs::write(
            sidecar_path_of(&entry).unwrap(),
            "{ categories: ['Logos'], keywords: ['brand'] }",
        )
        .unwrap();
        let metadata = read_sidecar_of(&entry).unwrap().unwrap();
        assert_eq!(metadata.categories, strings(&["Logos"]));
        assert_eq!(metadata.keywords, strings(&["brand"]));

        std::fs::write(sidecar_path_of(&entry).unwrap(), "{ tags: [] }").unwrap();
        assert!(read_sidecar_of(&entry).is_err());
        std::fs::write(sidecar_path_of(&entry).unwrap(), "{ id: 'coollab::Logo' }").unwrap();
        assert!(read_sidecar_of(&entry).is_err(), "an id naming a package");
    }
}
