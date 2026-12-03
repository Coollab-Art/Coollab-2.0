//! What identifies a library entry - its package and its id there, `coollab::Disk` - and where it
//! was read from, a file of a library or the built-in scenes, which identifies nothing: a file
//! renamed or moved keeps its entry's id when it declares one. See `311-Packages and Namesakes.md`.

use crate::{Format, MODULES_FOLDER};
use compiler::ModulePath;
use coollab_formats::BuiltInScene;
use scene_format::{EntryMetadata, split_entry_reference};
use std::fmt;
use std::path::{Path, PathBuf};
use utils::{Error, OptionExt, Result, ResultExt, internal_error, user_error};

/// The folders entries are read from, each a package: what every reference to one of its entries
/// names first, `coollab::Disk`, as an import names a module.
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
)]
pub enum Library {
    /// The library we ship, and the built-in scenes: the package `coollab`.
    Shipped,
    /// The user's own folder: the package `user`.
    User,
}

impl Library {
    /// The name of its package.
    pub fn package(self) -> &'static str {
        match self {
            Library::Shipped => "coollab",
            Library::User => "user",
        }
    }

    /// The library whose package is named `package`; a user error for none.
    pub fn of_package(package: &str) -> Result<Self> {
        [Library::Shipped, Library::User]
            .into_iter()
            .find(|library| library.package() == package)
            .ok_or_else(|| {
                user_error!("no package is named `{package}`").fix(
                    "name `coollab` for an entry Coollab ships, `user` for one of your library",
                )
            })
    }
}

/// Identifies an entry of a library: its package, and its id there - the one it declares
/// ([`EntryMetadata::id`]), else its file's name without the extension; a built-in scene's id; a
/// module's path under `Modules/` (`noise::value`). Saved in projects as it is written,
/// `coollab::Disk`.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct LibraryEntryId {
    pub package: Library,
    pub id: String,
}

impl fmt::Display for LibraryEntryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}::{}", self.package.package(), self.id)
    }
}

impl std::str::FromStr for LibraryEntryId {
    type Err = Error;

    /// As every reference names an entry, its package in full: `coollab::Disk`.
    fn from_str(reference: &str) -> Result<Self> {
        let (package, id) = split_entry_reference(reference)?;
        Ok(Self {
            package: Library::of_package(package).with_context(|| format!("in `{reference}`"))?,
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

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type": "string", "pattern": "^[a-z_]+::.+$"})
    }
}

impl LibraryEntryId {
    /// The built-in `scene`'s, in the package `coollab`.
    pub fn built_in(scene: &BuiltInScene) -> Self {
        Self {
            package: Library::Shipped,
            id: scene.id.to_owned(),
        }
    }

    /// The module at `path`'s; `None` for a package no library is.
    pub fn of_module(path: &ModulePath) -> Option<Self> {
        let (package, rest) = path.segments().split_first()?;
        Some(Self {
            package: Library::of_package(package).ok()?,
            id: rest.join("::"),
        })
    }
}

/// Where an entry was read from: a file of a library, or the scenes defined in Rust. Only what a
/// file's events are mapped to entries through: [`LibraryEntryId`] is what identifies one.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryLocation {
    /// A file of a library's folder.
    File {
        library: Library,
        /// Relative to the library's folder, with `/` between the folders and its extension:
        /// `ISF/gaussian.fs`.
        path: String,
    },
    /// A scene defined in Rust (`coollab_formats::built_in_scenes`), in no folder, by its id.
    BuiltIn { id: String },
}

/// Its path in its library, a built-in scene's id.
impl fmt::Display for EntryLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File { path, .. } => formatter.write_str(path),
            Self::BuiltIn { id } => formatter.write_str(id),
        }
    }
}

impl EntryLocation {
    /// The built-in `scene`'s.
    pub fn built_in(scene: &BuiltInScene) -> Self {
        Self::BuiltIn {
            id: scene.id.to_owned(),
        }
    }

    /// The library holding it: the shipped one for a built-in scene.
    pub fn library(&self) -> Library {
        match self {
            Self::File { library, .. } => *library,
            Self::BuiltIn { .. } => Library::Shipped,
        }
    }

    /// Its file's name without the extension, a built-in scene's id: what identifies an entry
    /// declaring no id, and names one declaring no name.
    pub fn file_stem(&self) -> &str {
        match self {
            Self::BuiltIn { id } => id,
            Self::File { path, .. } => Path::new(path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(path),
        }
    }

    /// The id of the entry it holds, which says of itself `metadata`: its declared id, else its
    /// file's name without the extension; a module's path under `Modules/`, whatever it declares,
    /// since an import names it by its path ([`Self::module_path`]).
    pub fn entry_id(&self, metadata: &EntryMetadata) -> LibraryEntryId {
        let id = match self {
            Self::File { path, .. } if self.is_module() => {
                let in_modules = (path.strip_prefix(MODULES_FOLDER))
                    .and_then(|rest| rest.strip_prefix('/'))
                    .unwrap_or(path);
                let without_extension = (Path::new(in_modules).extension())
                    .and_then(|extension| in_modules.strip_suffix(extension.to_str()?))
                    .and_then(|stem| stem.strip_suffix('.'))
                    .unwrap_or(in_modules);
                without_extension.replace('/', "::")
            }
            Self::File { .. } | Self::BuiltIn { .. } => {
                (metadata.id.clone()).unwrap_or_else(|| self.file_stem().to_owned())
            }
        };
        LibraryEntryId {
            package: self.library(),
            id,
        }
    }

    /// Whether it is the file of a module.
    fn is_module(&self) -> bool {
        match self {
            Self::File { path, .. } => Format::Module.recognizes(Path::new(path)),
            Self::BuiltIn { .. } => false,
        }
    }

    /// Its path as a module: its file's under its library's `Modules/`, its package its
    /// library's (`Modules/noise/value.wgsl` of the shipped library is `coollab::noise::value`). A
    /// user error for a file outside `Modules/`, or of a name an import cannot spell.
    pub fn module_path(&self) -> Result<ModulePath> {
        let Self::File { path, library } = self else {
            return Err(internal_error!(
                "the built-in scene '{self}' read as a module"
            ));
        };
        let in_modules = (path.strip_prefix(MODULES_FOLDER))
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(|| {
                user_error!("the module '{self}' is outside the `{MODULES_FOLDER}` folder")
                    .fix(format!("move it into `{MODULES_FOLDER}/`"))
            })?;
        let mut segments = vec![library.package().to_owned()];
        segments.extend(in_modules.split('/').map(str::to_owned));
        if let Some(file) = segments.last_mut()
            && let Some(stem) = Path::new(file.as_str())
                .file_stem()
                .and_then(|stem| stem.to_str())
        {
            *file = stem.to_owned();
        }
        ModulePath::new(segments).with_context(|| format!("the module '{self}'"))
    }

    /// Its path as a module ([`Self::module_path`]) for a module's file; `None` for another
    /// entry, and for a module outside `Modules/`.
    pub fn as_module(&self) -> Option<ModulePath> {
        if !self.is_module() {
            return None;
        }
        self.module_path().ok()
    }

    /// Where its file is in the library at `root`; an internal error for a built-in scene, which
    /// no file holds.
    pub fn path_in(&self, root: &Path) -> Result<PathBuf> {
        match self {
            Self::File { path, .. } => Ok(root.join(path)),
            Self::BuiltIn { id } => Err(internal_error!(
                "the built-in scene '{id}' is read from no folder"
            )),
        }
    }

    /// The file at `path`, of any depth inside `root`.
    pub fn from_path(path: &Path, library: Library, root: &Path) -> Result<Self> {
        let relative = path.strip_prefix(root).with_internal_context(|| {
            format!(
                "the scene file '{}' is not inside the library folder '{}'",
                path.display(),
                root.display()
            )
        })?;
        let components = relative
            .components()
            .map(|component| {
                component
                    .as_os_str()
                    .to_str()
                    .with_context(|| {
                        format!(
                            "the library file '{}' is not named in valid UTF-8",
                            path.display()
                        )
                    })
                    .fix("rename it with plain characters")
            })
            .collect::<Result<Vec<&str>>>()?;
        Ok(Self::File {
            library,
            path: components.join("/"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped(path: &str) -> EntryLocation {
        EntryLocation::File {
            library: Library::Shipped,
            path: path.to_owned(),
        }
    }

    /// An id is written with its package, and read back; one naming no package, or an unknown
    /// one, is refused.
    #[test]
    fn an_id_reads_as_it_is_written() {
        let disk: LibraryEntryId = "coollab::Disk".parse().unwrap();
        assert_eq!(disk.package, Library::Shipped);
        assert_eq!(disk.id, "Disk");
        assert_eq!(disk.to_string().parse::<LibraryEntryId>().unwrap(), disk);
        let json = serde_json::to_string(&disk).unwrap();
        assert_eq!(serde_json::from_str::<LibraryEntryId>(&json).unwrap(), disk);
        for refused in ["Disk", "nope::Disk", "coollab::", "user::"] {
            assert!(refused.parse::<LibraryEntryId>().is_err(), "{refused}");
        }
    }

    /// An entry is identified by the id it declares, else by its file's name without the
    /// extension, at any depth.
    #[test]
    fn an_id_is_the_declared_one_else_the_file_name() {
        let location = shipped("ISF/Blurs/Soft Blur.fs");
        let undeclared = location.entry_id(&EntryMetadata::default());
        assert_eq!(undeclared.to_string(), "coollab::Soft Blur");
        let declared = EntryMetadata {
            id: Some("Blur".to_owned()),
            ..EntryMetadata::default()
        };
        assert_eq!(location.entry_id(&declared).to_string(), "coollab::Blur");
    }

    /// A module is named from its library's `Modules/` folder, its package its library's.
    #[test]
    fn a_module_is_named_from_the_modules_folder() {
        let path = |location: EntryLocation| location.module_path().unwrap().to_string();
        assert_eq!(path(shipped("Modules/random.wgsl")), "coollab::random");
        assert_eq!(
            path(EntryLocation::File {
                library: Library::User,
                path: "Modules/noise/value.wgsl".to_owned()
            }),
            "user::noise::value"
        );
        let id = shipped("Modules/noise/value.wgsl").entry_id(&EntryMetadata::default());
        assert_eq!(id.to_string(), "coollab::noise::value");
        assert!(shipped("Bricks/colors.wgsl").module_path().is_err());
        assert!(shipped("Modules/Colors.wgsl").module_path().is_err());
    }

    #[test]
    fn a_location_is_the_path_at_the_root_or_nested() {
        let root = PathBuf::from("/tmp/nodes");
        for (path, expected) in [
            ("/tmp/nodes/coco.fs", "coco.fs"),
            (
                "/tmp/nodes/Blurs/Soft ones/coco.fs",
                "Blurs/Soft ones/coco.fs",
            ),
        ] {
            let location =
                EntryLocation::from_path(Path::new(path), Library::Shipped, &root).unwrap();
            assert_eq!(location, shipped(expected));
            assert_eq!(location.file_stem(), "coco");
            assert_eq!(location.path_in(&root).unwrap(), PathBuf::from(path));
        }
        let elsewhere = PathBuf::from("/elsewhere/foo.fs");
        assert!(EntryLocation::from_path(&elsewhere, Library::Shipped, &root).is_err());
    }
}
