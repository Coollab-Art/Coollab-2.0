//! Where a library entry was read from - a file of a library, or the built-in scenes - which
//! identifies nothing: a file renamed or moved keeps its entry's id ([`slots::LibraryEntryId`],
//! its package and its id there, `coollab::Disk`) when it declares one
//! ([`crate::LibraryEntry::derive_id`]). See `313-Entry Ids and Packages.md`.

use crate::{Format, MODULES_FOLDER};
use compiler::ModulePath;
use coollab_formats::BuiltInScene;
use compiler::ModuleVariant;
use slots::Package;
use std::fmt;
use std::path::{Path, PathBuf};
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// Where an entry was read from: a file of a library, or the scenes defined in Rust. Only what a
/// file's events are mapped to entries through: [`slots::LibraryEntryId`] is what identifies one.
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

    /// The name of its file without the extension: what identifies an entry declaring no id, and
    /// names one declaring no name. `None` for a built-in scene, which no file holds.
    pub fn file_stem(&self) -> Option<&str> {
        match self {
            Self::BuiltIn { .. } => None,
            Self::File { path, .. } => Path::new(path).file_stem()?.to_str(),
        }
    }

    pub fn is_module(&self) -> bool {
        match self {
            Self::File { path, .. } => Format::Module.recognizes(Path::new(path)),
            Self::BuiltIn { .. } => false,
        }
    }

    /// Its path as a module: its file's under its library's `Modules/`, its package its
    /// library's (`Modules/noise/value.wgsl` of the shipped library is `coollab::noise::value`),
    /// a file of a module written once per dimension named by its folder
    /// (`Modules/dimension/2d.wgsl` is `coollab::dimension`, [`Self::module_variant`]). A user
    /// error for a file outside `Modules/`, or of a name an import cannot spell.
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
        if let Some((folders, _)) = in_modules.rsplit_once('/') {
            segments.extend(folders.split('/').map(str::to_owned));
        }
        let stem =
            (self.file_stem()).with_context(|| format!("the module '{self}' has no name"))?;
        if self.module_variant().is_none() {
            segments.push(stem.to_owned());
        } else if segments.len() == 1 {
            return Err(user_error!(
                "the module '{self}', written for one dimension, is in no folder of its own"
            )
            .fix(format!(
                "move it into a folder of `{MODULES_FOLDER}/` named after the module, beside the file of the other dimension"
            )));
        }
        ModulePath::new(segments).with_context(|| format!("the module '{self}'"))
    }

    /// The dimension its file is written for, for a file of a module written once per dimension
    /// (`2d.wgsl`, `Angle.wgsl`, `compiler::ModuleVariant`); `None` for any other file.
    pub fn module_variant(&self) -> Option<ModuleVariant> {
        if !self.is_module() {
            return None;
        }
        ModuleVariant::of_file_stem(self.file_stem()?)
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
    use compiler::particles::Dimension;

    fn shipped(path: &str) -> EntryLocation {
        EntryLocation::File {
            package: Package::Coollab,
            path: path.to_owned(),
        }
    }

    /// A module is named from its library's `Modules/` folder, its package its library's.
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
        assert!(shipped("Bricks/colors.wgsl").module_path().is_err());
        assert!(shipped("Modules/Colors.wgsl").module_path().is_err());
    }

    /// The two files of a module written once per dimension are the one module of their folder.
    #[test]
    fn a_module_written_per_dimension_is_named_by_its_folder() {
        let two = shipped("Modules/dimension/2d.wgsl");
        let three = shipped("Modules/dimension/3d.wgsl");
        assert_eq!(two.module_path().unwrap().to_string(), "coollab::dimension");
        assert_eq!(two.module_path().unwrap(), three.module_path().unwrap());
        assert_eq!(
            (two.module_variant(), three.module_variant()),
            (
                Some(ModuleVariant::Dimension(Dimension::Two)),
                Some(ModuleVariant::Dimension(Dimension::Three))
            )
        );
        assert!(shipped("Modules/2d.wgsl").module_path().is_err());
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
            assert_eq!(location.file_stem(), Some("coco"));
            assert_eq!(location.path_in(&root).unwrap(), PathBuf::from(path));
        }
        let elsewhere = PathBuf::from("/elsewhere/foo.fs");
        assert!(EntryLocation::from_path(&elsewhere, Package::Coollab, &root).is_err());
    }
}
