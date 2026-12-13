//! What an entry read from a file, or built in, holds, whatever its format:
//! its source, which knows the files it reads, located as its holder locates
//! them - what a library entry holds, what an import brings and what a
//! project copies (`208-Project Assets.md`, `214-Scene Formats.md`). A
//! built-in scene reads no file: its source is its id. An entry is a scene
//! (a Brick playing simulation roles is also a rule, which a particle scene
//! places as one) or a module, which entries import and nothing places.

use compiler::hir_graph::HirGraph;
use compiler::particles::ParticleRule;
use compiler::{BoundSlots, ModulePath, SharedModuleResolver};
use coollab_formats::{
    BrickSource, BrickText, BuiltInSource, ModuleText, ParsedBrick, with_stand_in_functions,
};
use image_file::{ImageSource, image_interface};
use isf::IsfSource;
use runtime::operations::prelude::FilePixels;
use scene_format::{
    EntryDeclaration, FileFormat, FileOnDisk, ReadBy, SceneFormat, has_one_of_extensions,
};
use serde::{Deserialize, Serialize};
use slots::{DefaultFunction, Interface, LibraryEntryId};
use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;
use strum::{EnumIter, IntoEnumIterator};
use table::TableSource;
use tasks::TaskContext;
use utils::{Error, Result, StableHasher, internal_error, user_error};
use video_file::{VideoSource, video_interface};

/// An entry's source: a scene's, by its format, or a module's. Each serializes tagged by what its
/// entry is, `entry`, and a scene's also by its format, `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "entry", rename_all = "snake_case")]
pub enum CopySource<Location> {
    Scene(SceneCopySource<Location>),
    Module(ModuleText),
}

/// A scene's source, by format: the closed set of formats of scene Coollab
/// reads files of, and the scenes it defines in Rust, which read none. Each
/// variant's type, and what it does, is its format's.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SceneCopySource<Location> {
    Isf(IsfSource<Location>),
    Image(ImageSource<Location>),
    Video(VideoSource<Location>),
    Table(TableSource<Location>),
    Brick(BrickText),
    BuiltIn(BuiltInSource),
}

/// The formats of [`CopySource`], each a variant of it or of its scene's
/// source, which `CopySource::read` dispatches on.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    EnumIter,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Isf,
    Image,
    Video,
    Table,
    Brick,
    BuiltIn,
    Module,
}

impl<Location> CopySource<Location> {
    /// [`Self::try_map_files`], for a `locate` that cannot fail.
    pub fn map_files<To>(&self, mut locate: impl FnMut(&str, &Location) -> To) -> CopySource<To> {
        let Ok(mapped) =
            self.try_map_files(|name, location| Ok::<_, Infallible>(locate(name, location)));
        mapped
    }

    /// The same source, each file located where `locate` says from its name
    /// and where it is located now.
    pub fn try_map_files<To, E>(
        &self,
        locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<CopySource<To>, E> {
        Ok(match self {
            CopySource::Scene(scene) => CopySource::Scene(scene.try_map_files(locate)?),
            CopySource::Module(module) => CopySource::Module(module.clone()),
        })
    }

    /// Each file it reads, by name.
    pub fn files_by_name(&self) -> Box<dyn Iterator<Item = (&str, &Location)> + '_> {
        match self {
            CopySource::Scene(scene) => scene.files_by_name(),
            CopySource::Module(_) => Box::new(std::iter::empty()),
        }
    }

    /// Whether it is a module, which nothing places.
    pub fn is_module(&self) -> bool {
        match self {
            CopySource::Scene(_) => false,
            CopySource::Module(_) => true,
        }
    }

    /// Its scene's source; `None` for a module.
    pub fn scene(&self) -> Option<&SceneCopySource<Location>> {
        match self {
            CopySource::Scene(scene) => Some(scene),
            CopySource::Module(_) => None,
        }
    }
}

impl<Location> SceneCopySource<Location> {
    /// As [`CopySource::try_map_files`].
    pub fn try_map_files<To, E>(
        &self,
        locate: impl FnMut(&str, &Location) -> std::result::Result<To, E>,
    ) -> std::result::Result<SceneCopySource<To>, E> {
        Ok(match self {
            SceneCopySource::Isf(isf) => SceneCopySource::Isf(isf.try_map_files(locate)?),
            SceneCopySource::Image(image) => SceneCopySource::Image(image.try_map_files(locate)?),
            SceneCopySource::Video(video) => SceneCopySource::Video(video.try_map_files(locate)?),
            SceneCopySource::Table(table) => SceneCopySource::Table(table.try_map_files(locate)?),
            SceneCopySource::Brick(brick) => SceneCopySource::Brick(brick.clone()),
            SceneCopySource::BuiltIn(built_in) => SceneCopySource::BuiltIn(built_in.clone()),
        })
    }

    /// Each file it reads, by name.
    pub fn files_by_name(&self) -> Box<dyn Iterator<Item = (&str, &Location)> + '_> {
        match self {
            SceneCopySource::Isf(isf) => Box::new(isf.files_by_name()),
            SceneCopySource::Image(image) => Box::new(image.files_by_name()),
            SceneCopySource::Video(video) => Box::new(video.files_by_name()),
            SceneCopySource::Table(table) => Box::new(table.files_by_name()),
            SceneCopySource::Brick(_) | SceneCopySource::BuiltIn(_) => Box::new(std::iter::empty()),
        }
    }
}

impl CopySource<FileOnDisk> {
    /// What tells a version from another: a change to what it holds or to the
    /// bytes of a file it reads changes it, moving the files does not. Stored
    /// in projects: a change to how a source serializes changes every stored
    /// hash, and offers each library copy as an update, which is accepted
    /// (`224-Scenes as Called Functions.md`). Its own: the modules it imports
    /// are entries of their own, whose versions its holder adds to it
    /// (`SceneLibrary`).
    pub fn version_hash(&self) -> u64 {
        // One reading no file serializes as its files' hashes would: hashed as it is, uncopied.
        if self.files_by_name().next().is_none() {
            return hash_serialized(self);
        }
        hash_serialized(&self.map_files(|_, file| file.content_hash))
    }

    /// Its code parsed once, for all that reading it as an entry asks of it.
    pub fn parsed(&self) -> Result<ParsedSource<'_>> {
        Ok(match self {
            CopySource::Scene(SceneCopySource::Brick(brick)) => ParsedSource::Brick(brick.parse()?),
            CopySource::Scene(
                SceneCopySource::Isf(_)
                | SceneCopySource::Image(_)
                | SceneCopySource::Video(_)
                | SceneCopySource::Table(_)
                | SceneCopySource::BuiltIn(_),
            )
            | CopySource::Module(_) => ParsedSource::Unparsed(self),
        })
    }

    /// The format of the file at `path`, told from its name; `None` for a
    /// format we don't read.
    pub fn format_of(path: &Path) -> Option<Format> {
        Format::iter().find(|format| format.recognizes(path))
    }
}

/// A source, its code parsed once ([`CopySource::parsed`]).
pub enum ParsedSource<'a> {
    /// A Brick's blocks.
    Brick(Arc<ParsedBrick>),
    /// A source of any other format, which parses nothing ahead of what is asked of it.
    Unparsed(&'a CopySource<FileOnDisk>),
}

impl ParsedSource<'_> {
    /// What its file declares of it ([`FileFormat::declaration`]).
    pub fn declaration(&self) -> Result<EntryDeclaration> {
        match self {
            ParsedSource::Brick(brick) => Ok(brick.declaration()),
            ParsedSource::Unparsed(source) => source.declaration(),
        }
    }

    /// The modules its code imports, each once, without resolving them: a Brick's, a module's;
    /// none for a format of no WGSL.
    pub fn imported_modules(&self) -> Result<Vec<ModulePath>> {
        match self {
            ParsedSource::Brick(brick) => brick.imported_modules(),
            ParsedSource::Unparsed(CopySource::Module(module)) => module.imported_modules(),
            ParsedSource::Unparsed(CopySource::Scene(_)) => Ok(Vec::new()),
        }
    }

    /// The entries its inputs place as their default functions
    /// (`slots::InputSlot::default_function`): a Brick's without loading it, another scene's read
    /// off its interface; none for a module.
    pub fn default_functions(&self) -> Result<Vec<LibraryEntryId>> {
        match self {
            ParsedSource::Brick(brick) => brick.default_functions(),
            ParsedSource::Unparsed(CopySource::Scene(_)) => {
                let (interface, _, _) = self.interface_and_rule(&SharedModuleResolver::none())?;
                Ok((interface.inputs.iter())
                    .filter_map(|input| input.default_function.as_ref())
                    .flat_map(DefaultFunction::entries)
                    .cloned()
                    .collect())
            }
            ParsedSource::Unparsed(CopySource::Module(_)) => Ok(Vec::new()),
        }
    }

    /// The pins of a UiNode placing it as a scene - none for a module -, each input placing a
    /// function and declaring none taking its role's, else its type's (`with_stand_in_functions`),
    /// and what loaded differently from what the source asked for, a Brick's imports resolved
    /// through `modules`, its holder's; and the rule of a Brick playing simulation roles,
    /// reflected while verifying it: naga validates its WGSL in each dimension.
    pub fn interface_and_rule(
        &self,
        modules: &SharedModuleResolver,
    ) -> Result<(Interface, Vec<Error>, Option<ParticleRule>)> {
        let source = match self {
            ParsedSource::Brick(brick) => {
                let (interface, rule) = brick.interface_and_rule_with(modules)?;
                return Ok((interface, brick.warnings().to_vec(), rule));
            }
            ParsedSource::Unparsed(source) => source,
        };
        let (interface, warnings) = match source {
            CopySource::Scene(SceneCopySource::Isf(isf)) => isf.interface(),
            CopySource::Scene(SceneCopySource::Image(image)) => image.interface(),
            CopySource::Scene(SceneCopySource::Video(video)) => video.interface(),
            CopySource::Scene(SceneCopySource::Table(table)) => table.interface(),
            CopySource::Scene(SceneCopySource::BuiltIn(built_in)) => built_in.interface(),
            CopySource::Scene(SceneCopySource::Brick(_)) => Err(internal_error!(
                "a Brick left unparsed: `CopySource::parsed` parses every one"
            )),
            CopySource::Module(_) => Ok((Interface::default(), Vec::new())),
        }?;
        Ok((with_stand_in_functions(interface)?, warnings, None))
    }
}

/// A scene's source as its holder loads it: its files located, a Brick paired with what its
/// imports resolve through - a library its packages, a project the copies of the modules its copy
/// stores.
#[derive(Debug, Clone)]
pub enum LoadableScene {
    Isf(IsfSource<FileOnDisk>),
    Image(ImageSource<FileOnDisk>),
    Video(VideoSource<FileOnDisk>),
    Table(TableSource<FileOnDisk>),
    Brick(BrickSource),
    BuiltIn(BuiltInSource),
}

impl SceneCopySource<FileOnDisk> {
    /// It loaded with a Brick's imports resolved through `modules`, its holder's.
    pub fn with_modules(self, modules: SharedModuleResolver) -> LoadableScene {
        match self {
            SceneCopySource::Isf(isf) => LoadableScene::Isf(isf),
            SceneCopySource::Image(image) => LoadableScene::Image(image),
            SceneCopySource::Video(video) => LoadableScene::Video(video),
            SceneCopySource::Table(table) => LoadableScene::Table(table),
            SceneCopySource::Brick(brick) => LoadableScene::Brick(brick.with_modules(modules)),
            SceneCopySource::BuiltIn(built_in) => LoadableScene::BuiltIn(built_in),
        }
    }

    /// As [`CopySource::version_hash`], for a scene no copy holds: one a test builds.
    pub fn version_hash(&self) -> u64 {
        // One reading no file serializes as its files' hashes would: hashed as it is, uncopied.
        if self.files_by_name().next().is_none() {
            return hash_serialized(self);
        }
        let Ok(hashed) = self.try_map_files(|_, file| Ok::<_, Infallible>(file.content_hash));
        hash_serialized(&hashed)
    }
}

/// The stable hash of what `source`, its files replaced by their hashes,
/// serializes to.
#[expect(
    clippy::unwrap_used,
    reason = "a source of strings and optional integers, whose maps are keyed by strings, always serializes"
)]
pub(crate) fn hash_serialized(source: &impl Serialize) -> u64 {
    let mut hasher = StableHasher::new();
    serde_json::to_writer(&mut hasher, source).unwrap();
    hasher.finish()
}

impl Format {
    /// The extensions of its files; none for a format of no file.
    pub fn extensions(self) -> Vec<&'static str> {
        match self {
            Format::Isf => IsfSource::<FileOnDisk>::extensions(),
            Format::Image => ImageSource::<FileOnDisk>::extensions(),
            Format::Video => VideoSource::<FileOnDisk>::extensions(),
            Format::Table => TableSource::<FileOnDisk>::extensions(),
            Format::Brick => BrickText::extensions(),
            Format::BuiltIn => Vec::new(),
            Format::Module => ModuleText::extensions(),
        }
    }

    /// The other files one of its files may read (`FileFormat::reads`).
    pub fn reads(self) -> Vec<(&'static str, ReadBy)> {
        match self {
            Format::Isf => IsfSource::<FileOnDisk>::reads(),
            Format::Image => ImageSource::<FileOnDisk>::reads(),
            Format::Video => VideoSource::<FileOnDisk>::reads(),
            Format::Table => TableSource::<FileOnDisk>::reads(),
            Format::Brick => BrickText::reads(),
            Format::BuiltIn => Vec::new(),
            Format::Module => ModuleText::reads(),
        }
    }

    /// Whether `path` is a file of it, by its extension.
    pub fn recognizes(self, path: &Path) -> bool {
        has_one_of_extensions(path, &self.extensions())
    }

    /// Whether it is a format of scenes: all but the modules'.
    fn is_of_scenes(self) -> bool {
        match self {
            Format::Isf
            | Format::Image
            | Format::Video
            | Format::Table
            | Format::Brick
            | Format::BuiltIn => true,
            Format::Module => false,
        }
    }

    /// The interface every file of it is placed with before its file is known; `None` when each
    /// file declares its own.
    pub fn shared_interface(self) -> Result<Option<Interface>> {
        Ok(match self {
            // A `Color`, which an HDR or EXR file makes `Radiance` once picked.
            // TODO(Assets) a wired path holds any file: it will want `Radiance`, or a type
            // generic over both.
            Format::Image => Some(image_interface(FilePixels::Color)?),
            Format::Video => Some(video_interface()?),
            Format::Isf | Format::Table | Format::Brick | Format::BuiltIn | Format::Module => None,
        })
    }

    /// Whether its scene is exactly its one file, kept as is: one that may be linked or moved
    /// into a project rather than copied.
    pub fn is_kept_as_its_file(self) -> bool {
        match self {
            Format::Image | Format::Video | Format::Table => true,
            // A Brick's text is copied into the project, an ISF with the files it reads.
            Format::Isf | Format::Brick | Format::BuiltIn | Format::Module => false,
        }
    }

    /// An error when a file of it can't be imported as a scene.
    pub fn verify_importable(self) -> Result<()> {
        match self {
            // A module comes in with the Bricks importing it, a hidden copy of the library's: one
            // imported alone would be no entry anything uses.
            Format::Module => Err(user_error!("a module is placed by no node").fix(
                "put it in the `Modules/` folder of your library, where Bricks import it from",
            )),
            Format::BuiltIn => Err(internal_error!("a built-in scene is held by no file")),
            Format::Isf | Format::Image | Format::Video | Format::Table | Format::Brick => Ok(()),
        }
    }

    /// What it is called, to the user.
    pub fn name(self) -> &'static str {
        match self {
            Format::Isf => "ISF",
            Format::Image => "Image",
            Format::Video => "Video",
            Format::Table => "Table",
            Format::Brick => "Brick",
            Format::BuiltIn => "Built-in scene",
            Format::Module => "Module",
        }
    }

    /// What several of its files are called, to the user.
    pub fn plural_name(self) -> &'static str {
        match self {
            Format::Isf => "ISFs",
            Format::Image => "Images",
            Format::Video => "Videos",
            Format::Table => "Tables",
            Format::Brick => "Bricks",
            Format::BuiltIn => "Built-in scenes",
            Format::Module => "Modules",
        }
    }

    /// What else a user may search for to find it, besides its name and extensions.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Format::Image => &["picture", "photo"],
            Format::Video => &["movie", "clip", "footage"],
            Format::Isf | Format::Table | Format::Brick | Format::BuiltIn | Format::Module => &[],
        }
    }

    /// What a file of it is, to the user; `None` for a format of no file.
    fn description(self) -> Option<&'static str> {
        match self {
            Format::Isf => Some("an ISF (`.fs`)"),
            Format::Image => Some("an image"),
            Format::Video => Some("a video"),
            Format::Table => Some("a table (`.csv`)"),
            Format::Brick => Some("a Brick (`.clbbrick`)"),
            Format::BuiltIn => None,
            Format::Module => Some("a module (`.wgsl`)"),
        }
    }
}

/// Dispatches to the format of the file: `CopySource` reads any format
/// Coollab knows.
impl FileFormat for CopySource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        Format::iter().flat_map(Format::extensions).collect()
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        Format::iter().flat_map(Format::reads).collect()
    }

    fn read(path: &Path) -> Result<Self> {
        if ModuleText::recognizes(path) {
            Ok(CopySource::Module(ModuleText::read(path)?))
        } else {
            Ok(CopySource::Scene(read_scene(path, Format::iter())?))
        }
    }

    fn declaration(&self) -> Result<EntryDeclaration> {
        match self {
            CopySource::Scene(scene) => scene.declaration(),
            CopySource::Module(module) => module.declaration(),
        }
    }
}

/// Dispatches to the format of the file, of scenes only.
impl FileFormat for SceneCopySource<FileOnDisk> {
    fn extensions() -> Vec<&'static str> {
        (Format::iter().filter(|format| format.is_of_scenes()))
            .flat_map(Format::extensions)
            .collect()
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        (Format::iter().filter(|format| format.is_of_scenes()))
            .flat_map(Format::reads)
            .collect()
    }

    fn read(path: &Path) -> Result<Self> {
        read_scene(path, Format::iter().filter(|format| format.is_of_scenes()))
    }

    /// A built-in scene's, which no file holds, is its definition's.
    fn declaration(&self) -> Result<EntryDeclaration> {
        match self {
            SceneCopySource::Isf(isf) => isf.declaration(),
            SceneCopySource::Image(image) => image.declaration(),
            SceneCopySource::Video(video) => video.declaration(),
            SceneCopySource::Table(table) => table.declaration(),
            SceneCopySource::Brick(brick) => brick.declaration(),
            SceneCopySource::BuiltIn(built_in) => built_in.scene()?.declaration(),
        }
    }
}

/// The scene at `path`; a user error naming `formats` when it is a file of
/// none of the formats of scenes among them.
fn read_scene(
    path: &Path,
    formats: impl Iterator<Item = Format> + Clone,
) -> Result<SceneCopySource<FileOnDisk>> {
    let format = (formats.clone())
        .find(|format| format.is_of_scenes() && format.recognizes(path))
        .ok_or_else(|| {
            let read: Vec<&str> = formats.filter_map(Format::description).collect();
            user_error!("'{}' is not a file of a format we read", path.display())
                .fix(format!("import {}", read.join(" or ")))
        })?;
    Ok(match format {
        Format::Isf => SceneCopySource::Isf(IsfSource::read(path)?),
        Format::Image => SceneCopySource::Image(ImageSource::read(path)?),
        Format::Video => SceneCopySource::Video(VideoSource::read(path)?),
        Format::Table => SceneCopySource::Table(TableSource::read(path)?),
        Format::Brick => SceneCopySource::Brick(BrickText::read(path)?),
        Format::BuiltIn | Format::Module => {
            return Err(internal_error!(
                "'{}' read as a scene of the format {format:?}, which no file of a scene holds",
                path.display()
            ));
        }
    })
}

impl SceneFormat for LoadableScene {
    /// Its format's, each input placing a function and declaring none taking its role's, else its
    /// type's (`with_stand_in_functions`), as its library entry's does.
    fn interface(&self) -> Result<(Interface, Vec<Error>)> {
        let (interface, warnings) = match self {
            LoadableScene::Isf(isf) => isf.interface(),
            LoadableScene::Image(image) => image.interface(),
            LoadableScene::Video(video) => video.interface(),
            LoadableScene::Table(table) => table.interface(),
            LoadableScene::Brick(brick) => brick.interface(),
            LoadableScene::BuiltIn(built_in) => built_in.interface(),
        }?;
        Ok((with_stand_in_functions(interface)?, warnings))
    }

    async fn build_graph(
        &self,
        scene_name: &str,
        bound: &BoundSlots,
        task: &TaskContext,
    ) -> Result<(HirGraph, Vec<Error>)> {
        match self {
            LoadableScene::Isf(isf) => isf.build_graph(scene_name, bound, task).await,
            LoadableScene::Image(image) => image.build_graph(scene_name, bound, task).await,
            LoadableScene::Video(video) => video.build_graph(scene_name, bound, task).await,
            LoadableScene::Table(table) => table.build_graph(scene_name, bound, task).await,
            LoadableScene::Brick(brick) => brick.build_graph(scene_name, bound, task).await,
            LoadableScene::BuiltIn(built_in) => built_in.build_graph(scene_name, bound, task).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a project stores, and hashes: each entry's source tagged by what
    /// it is, a scene's by its format too.
    #[test]
    fn each_source_serializes_tagged_by_its_entry_and_its_format() {
        let module: CopySource<FileOnDisk> = CopySource::Module(ModuleText {
            text: std::sync::Arc::from("module"),
            dimension: None,
        });
        let built_in: CopySource<FileOnDisk> =
            CopySource::Scene(SceneCopySource::BuiltIn(BuiltInSource {
                id: "table.sort".to_owned(),
            }));
        for (source, json) in [
            (&module, r#"{"entry":"module","text":"module"}"#),
            (
                &built_in,
                r#"{"entry":"scene","kind":"built_in","id":"table.sort"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(source).unwrap(), json);
            let read: CopySource<FileOnDisk> = serde_json::from_str(json).unwrap();
            assert_eq!(&read, source);
        }
        let unknown =
            serde_json::from_str::<CopySource<FileOnDisk>>(r#"{"entry":"scene","kind":"nope"}"#);
        assert!(unknown.is_err());
    }
}
