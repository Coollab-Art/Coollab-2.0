//! Where a library entry was read from - a file of a library, or the built-in scenes - which
//! identifies nothing: a file renamed or moved keeps its entry's id ([`LibraryEntryId`], its
//! package and its id there, `coollab::Disk`) when it declares one. See
//! `313-Entry Ids and Packages.md`.

use crate::{Format, MODULES_FOLDER};
use compiler::ModulePath;
use coollab_formats::BuiltInScene;
use slots::{LibraryEntryId, Package};
use std::fmt;
use std::path::{Path, PathBuf};
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// Where an entry was read from: a file of a library, or the scenes defined in Rust. Only what a
/// file's events are mapped to entries through: [`LibraryEntryId`] is what identifies one.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryLocation {
    /// A file of a library's folder.
    File {
        package: Package,
        /// Relative to the library's folder, with `/` between the folders and its extension:
        /// `ISF/gaussian.fs`.
        path: String,
    },
    /// A scene defined in Rust (`coollab_formats::built_in_scenes`), in no folder, by its id.
    BuiltIn { id: String },
}

/// A file's path in its library, or a built-in scene's id.
impl fmt::Display for EntryLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File { path, .. } => formatter.write_str(path),
            Self::BuiltIn { id } => formatter.write_str(id),
        }
    }
}

impl EntryLocation {
    /// The location of the built-in `scene`.
    pub fn built_in(scene: &BuiltInScene) -> Self {
        Self::BuiltIn {
            id: scene.id.to_owned(),
        }
    }

    /// `coollab` for a built-in scene.
    pub fn package(&self) -> Package {
        match self {
            Self::File { package, .. } => *package,
            Self::BuiltIn { .. } => Package::Coollab,
        }
    }

    /// The name of its file without the extension, or a built-in scene's id: what identifies an
    /// entry declaring no id, and names one declaring no name.
    pub fn file_stem(&self) -> &str {
        match self {
            Self::BuiltIn { id } => id,
            Self::File { path, .. } => Path::new(path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(path),
        }
    }

    /// The id of the entry it holds, which declares `declared_id`: a module's path under
    /// `Modules/` whatever it declares, since an import names it by its path
    /// ([`Self::module_path`]); else its declared id, else its file's name without the
    /// extension. A user error for a module [`Self::module_path`] refuses.
    pub fn entry_id(&self, declared_id: Option<&str>) -> Result<LibraryEntryId> {
        if !self.is_module() {
            return Ok(self.declared_entry_id(declared_id));
        }
        let path = self.module_path()?;
        Ok(LibraryEntryId {
            package: self.package(),
            id: path.segments()[1..].join("::"),
        })
    }

    /// [`Self::entry_id`] for an entry other than a module.
    pub(crate) fn declared_entry_id(&self, declared_id: Option<&str>) -> LibraryEntryId {
        LibraryEntryId {
            package: self.package(),
            id: declared_id.unwrap_or_else(|| self.file_stem()).to_owned(),
        }
    }

    pub fn is_module(&self) -> bool {
        match self {
            Self::File { path, .. } => Format::Module.recognizes(Path::new(path)),
            Self::BuiltIn { .. } => false,
        }
    }

    /// Its path as a module: its file's under its library's `Modules/`, its package its
    /// library's (`Modules/noise/value.wgsl` of the shipped library is `coollab::noise::value`). A
    /// user error for a file outside `Modules/`, or of a name an import cannot spell.
    pub fn module_path(&self) -> Result<ModulePath> {
        let Self::File { path, package } = self else {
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
        let mut segments = vec![package.name().to_owned()];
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

    /// The file at `path`, of any depth inside `root`, the folder of `package`'s library.
    pub fn from_path(path: &Path, package: Package, root: &Path) -> Result<Self> {
        let relative = path.strip_prefix(root).with_internal_context(|| {
            format!(
                "the library file '{}' is not inside the library folder '{}'",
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
            package,
            path: components.join("/"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped(path: &str) -> EntryLocation {
        EntryLocation::File {
            package: Package::Coollab,
            path: path.to_owned(),
        }
    }

    /// An entry is identified by the id it declares, else by its file's name without the
    /// extension, at any depth.
    #[test]
    fn an_id_is_the_declared_one_else_the_file_name() {
        let location = shipped("ISF/Blurs/Soft Blur.fs");
        let undeclared = location.entry_id(None).unwrap();
        assert_eq!(undeclared.to_string(), "coollab::Soft Blur");
        let declared = location.entry_id(Some("Blur")).unwrap();
        assert_eq!(declared.to_string(), "coollab::Blur");
    }

    /// A module is named from its library's `Modules/` folder, its package its library's, and its
    /// id, nested, reads back as it is written.
    #[test]
    fn a_module_is_named_from_the_modules_folder() {
        let path = |location: EntryLocation| location.module_path().unwrap().to_string();
        assert_eq!(path(shipped("Modules/random.wgsl")), "coollab::random");
        assert_eq!(
            path(EntryLocation::File {
                package: Package::User,
                path: "Modules/noise/value.wgsl".to_owned()
            }),
            "user::noise::value"
        );
        let id = shipped("Modules/noise/value.wgsl")
            .entry_id(Some("Ignored"))
            .unwrap();
        assert_eq!(id.to_string(), "coollab::noise::value");
        assert_eq!(id.to_string().parse::<LibraryEntryId>().unwrap(), id);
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
                EntryLocation::from_path(Path::new(path), Package::Coollab, &root).unwrap();
            assert_eq!(location, shipped(expected));
            assert_eq!(location.file_stem(), "coco");
            assert_eq!(location.path_in(&root).unwrap(), PathBuf::from(path));
        }
        let elsewhere = PathBuf::from("/elsewhere/foo.fs");
        assert!(EntryLocation::from_path(&elsewhere, Package::Coollab, &root).is_err());
    }
}
