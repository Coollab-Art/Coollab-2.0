//! A `.coollab-scene` file: a zip of the scene, as versioned JSON5, and of
//! the files it uses, so it opens on any machine. Read and written off the UI
//! thread, the files streamed through rather than held in memory.

use crate::document::{SCENE_FILE_MIGRATIONS, SceneFile};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use utils::{Result, ResultExt, user_error};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

/// The scene, inside the zip; the files sit next to it at the paths a
/// project's `assets` gives them.
const SCENE_ENTRY: &str = "scene.json5";

/// Writes `scene` to `path`, with the files its assets name. Written next to
/// it first, so a write that fails leaves the file that was there.
pub fn write_scene_package(path: &Path, scene: &SceneFile) -> Result<()> {
    let partial = path.with_extension("coollab-scene.part");
    let written = write_zip(&partial, scene).and_then(|()| {
        std::fs::rename(&partial, path)
            .with_context(|| format!("could not write '{}'", path.display()))
    });
    if written.is_err() {
        // Nothing to keep of a write that failed; nothing to say if it is
        // already gone.
        let _ = std::fs::remove_file(&partial);
    }
    written
}

fn write_zip(path: &Path, scene: &SceneFile) -> Result<()> {
    let fail = || format!("could not write '{}'", path.display());
    let file = File::create(path).with_context(fail)?;
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(SCENE_ENTRY, SimpleFileOptions::default())
        .with_internal_context(fail)?;
    zip.write_all(&persistence::encode_versioned(
        SCENE_FILE_MIGRATIONS,
        scene,
    )?)
    .with_context(fail)?;
    // Images and videos are compressed already.
    let stored = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);
    for (id, portable) in &scene.nodes.assets {
        let Some(source) = &portable.file else {
            continue;
        };
        let mut source = File::open(source)
            .with_context(|| format!("could not read '{}'", source.display()))
            .fix("check the scene's files are all there")?;
        zip.start_file(entry_name(&portable.asset.path(*id)), stored)
            .with_internal_context(fail)?;
        std::io::copy(&mut source, &mut zip).with_context(fail)?;
    }
    zip.finish().with_internal_context(fail)?;
    Ok(())
}

/// The scene the file at `path` holds, its files unpacked into the project at
/// `project_folder` - those it already has left as they are.
pub fn read_scene_package(path: &Path, project_folder: &Path) -> Result<SceneFile> {
    let not_ours = || {
        user_error!("'{}' is not a scene file", path.display())
            .fix("choose a file exported from Coollab")
    };
    let file =
        File::open(path).with_context(|| format!("could not open '{}'", path.display()))?;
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
    for (id, portable) in &mut scene.nodes.assets {
        let relative = portable.asset.path(*id);
        let Ok(mut packed) = zip.by_name(&entry_name(&relative)) else {
            continue;
        };
        let target = project_folder.join(&relative);
        if !target.exists() {
            // Next to it first, so an unpacking cut short leaves no half file
            // the project would take for the whole.
            let partial = target.with_extension("part");
            utils::create_parent_folder(&target)?;
            let mut unpacked = File::create(&partial)
                .with_context(|| format!("could not write '{}'", partial.display()))?;
            std::io::copy(&mut packed, &mut unpacked)
                .with_context(|| format!("could not unpack '{}'", relative.display()))?;
            drop(unpacked);
            std::fs::rename(&partial, &target)
                .with_context(|| format!("could not write '{}'", target.display()))?;
        }
        // In the project now: nothing to copy in.
        portable.file = None;
    }
    Ok(scene)
}

/// A zip names its entries with forward slashes.
fn entry_name(relative: &Path) -> String {
    relative.to_string_lossy().replace('\\', "/")
}
