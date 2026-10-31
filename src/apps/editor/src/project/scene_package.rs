//! A `.coollab-scene` file: a zip of the scene, as versioned JSON5, and of
//! the files it uses, so it opens on any machine. Read and written off the UI
//! thread.

use crate::document::{ASSETS_FOLDER, SCENE_FILE_MIGRATIONS, SceneFile};
use crate::files::write_file;
use std::io::{Read, Write};
use std::path::Path;
use utils::{OptionExt, Result, ResultExt, user_error};

/// The scene, inside the zip.
const SCENE_ENTRY: &str = "scene.json5";
/// The files, inside the zip: named as in a project's `assets`.
const ASSETS_ENTRY: &str = "assets";

/// Writes `scene` to `path`, with the files its assets name.
pub fn write_scene_package(path: &Path, scene: &SceneFile) -> Result<()> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let fail = "could not write the scene file";
    zip.start_file(SCENE_ENTRY, options)
        .internal_context(fail)?;
    zip.write_all(&persistence::encode_versioned(
        SCENE_FILE_MIGRATIONS,
        scene,
    )?)
    .internal_context(fail)?;
    for (id, portable) in &scene.nodes.assets {
        let Some(file) = &portable.file else {
            continue;
        };
        let bytes = std::fs::read(file)
            .with_context(|| format!("could not read '{}'", file.display()))
            .fix("check the scene's files are all there")?;
        let name = portable.asset.path(*id);
        let name = name
            .file_name()
            .with_internal_context(|| format!("asset {id} has no file name"))?;
        zip.start_file(
            format!("{ASSETS_ENTRY}/{}", name.to_string_lossy()),
            options,
        )
        .internal_context(fail)?;
        zip.write_all(&bytes).internal_context(fail)?;
    }
    let bytes = zip.finish().internal_context(fail)?.into_inner();
    write_file(path, &bytes)
}

/// The scene the file at `path` holds, its files unpacked into the project at
/// `project_folder` - those it already has left as they are.
pub fn read_scene_package(path: &Path, project_folder: &Path) -> Result<SceneFile> {
    let not_ours = || {
        user_error!("'{}' is not a scene file", path.display())
            .fix("choose a file exported from Coollab")
    };
    let file = std::fs::File::open(path)
        .with_context(|| format!("could not open '{}'", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| not_ours())?;
    let mut text = String::new();
    zip.by_name(SCENE_ENTRY)
        .map_err(|_| not_ours())?
        .read_to_string(&mut text)
        .map_err(|_| not_ours())?;
    let mut scene: SceneFile = persistence::decode_versioned(
        &text,
        SCENE_FILE_MIGRATIONS,
        &format!("'{}'", path.display()),
    )?;
    let assets_folder = project_folder.join(ASSETS_FOLDER);
    for (id, portable) in &mut scene.nodes.assets {
        let target = project_folder.join(portable.asset.path(*id));
        let Some(name) = target.file_name() else {
            continue;
        };
        let entry = format!("{ASSETS_ENTRY}/{}", name.to_string_lossy());
        let Ok(mut packed) = zip.by_name(&entry) else {
            continue;
        };
        if !target.exists() {
            let mut bytes = Vec::new();
            packed
                .read_to_end(&mut bytes)
                .with_context(|| format!("could not read '{entry}' in '{}'", path.display()))?;
            std::fs::create_dir_all(&assets_folder)
                .with_context(|| format!("could not create '{}'", assets_folder.display()))?;
            persistence::write(&target, &bytes)?;
        }
        // In the project now: nothing to copy in.
        portable.file = None;
    }
    Ok(scene)
}
