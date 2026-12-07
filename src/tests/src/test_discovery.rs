//! Finds the file-based kinds' tests on disk (ISF, models) and
//! enforces the layout every kind shares:
//!
//! ```text
//! src/<kind>_tests/
//!   <shared assets, mod.rs>          kind-wide, not tests
//!   <group>/
//!     <test_name>.<ext>              single-file test: the name carries identity
//!     <test_name>/                   2+ file test: the folder carries identity
//!       <fixed entry name>.<ext>     `shader.fs`, `model.gltf`, ...
//!       <fixed entry name>.<ext2>    a second *source* of the same test
//!       config.json5
//!       <assets>                     free names, and may nest - see below
//! ```
//!
//! Exactly three levels of *tests*: kind, group, test. Everything identifying a
//! test is reached by a fixed name, so renaming a test is renaming one directory
//! and nothing can drift out of sync with it. The graph kind follows the same
//! layout but derives its identity from `module_path!()` instead (see
//! `graph_tests`), since its tests are Rust functions rather than data files.
//!
//! Several entry files in one folder are several *sources* of one test, not
//! several tests: the same model exported to obj and to glTF, rendered against a
//! single shared reference so that they must agree. They differ only by
//! extension, since the stem is fixed - which is also what names each source.
//! Why that beats a folder per format: `158-Test Sources.md`.
//!
//! A test folder's *assets* may nest, because upstream glTF models ship their
//! textures in a subfolder and reference them by relative URI - flattening those
//! would mean carrying local edits to vendored files. What stays forbidden is a
//! test inside a test, which is why the entry-file search looks through asset
//! subfolders instead of ignoring them.

use crate::Result;
use crate::fs::{display_relative_path, extension, has_extension, sorted_dir_entries};
use crate::load_variants::load_compared_variants;
use crate::test_definition::{ComparedVariant, Judgement, Source};
use compiler::hir_graph::ErasedHirNode;
use std::path::{Path, PathBuf};
use utils::{ResultExt, user_error};

/// Fixed name of a test folder's config, in every kind.
const CONFIG_FILE_NAME: &str = "config.json5";

/// What one kind's files look like, so `discover_tests` can recognise them.
pub struct KindLayout {
    /// The kind's root, e.g. `<crate>/src/isf_tests`.
    pub root: PathBuf,
    /// Extensions marking a file as a test's entry point (lowercase, no dot).
    pub entry_extensions: Vec<String>,
    /// Stem the entry file must use inside a test folder: `shader`, `model`, etc.
    pub entry_stem: &'static str,
}

/// One test found on disk.
pub struct DiscoveredTest {
    /// The files to compile: the `.fs` / model files. Several of them
    /// are several *sources* of the one test - see `sources_from_entries`.
    pub entries: Vec<PathBuf>,
    /// The test's name: its folder's name, or the file's stem when single-file.
    pub name: String,
    /// The group it lives in - `TestDef::group`, and what `--group` matches.
    pub group: String,
    /// Where this test's variants would be declared. `None` for a single-file test,
    /// which cannot have any.
    config: Option<PathBuf>,
}

/// One `Source` per entry file, named by its extension when the test holds
/// several. A test folder with `model.obj` beside `model.gltf` is one test
/// asserting that both render the same image, not two tests - which is why the
/// entry files carry the same fixed stem and differ only by extension.
pub fn sources_from_entries(
    entries: Vec<PathBuf>,
    build_node: fn(&Path) -> Result<Box<dyn ErasedHirNode>>,
) -> Vec<Source> {
    let has_several = entries.len() > 1;
    entries
        .into_iter()
        .map(|entry| {
            let name = has_several.then(|| extension(&entry).unwrap_or_default());
            let build = move || build_node(&entry);
            match name {
                Some(name) => Source::named(name, build),
                None => Source::only(build),
            }
        })
        .collect()
}

impl DiscoveredTest {
    /// How the test is judged: against references, on the variants from its
    /// `config.json5`, or the single default variant when it declares none.
    /// Loaded at discovery, and a malformed file is the failure of this test
    /// alone.
    pub fn judgement(&self) -> Result<Judgement> {
        let Some(config) = &self.config else {
            return Ok(Judgement::Compared(vec![ComparedVariant::default()]));
        };
        load_compared_variants(config)
            .map(Judgement::Compared)
            .with_context(|| format!("Failed to load '{CONFIG_FILE_NAME}'"))
    }
}

/// Every test under `layout.root`. Errors when the layout above is violated, rather
/// than silently skipping the offending test.
pub fn discover_tests(layout: &KindLayout) -> Result<Vec<DiscoveredTest>> {
    if !layout.root.is_dir() {
        return Err(user_error!(
            "'{}' does not exist.",
            display_relative_path(&layout.root),
        ));
    }

    let mut tests = Vec::new();
    for entry in sorted_dir_entries(&layout.root)? {
        if entry.is_dir() {
            let group = dir_name(&entry)?;
            tests.extend(tests_in_group(layout, &entry, &group)?);
        } else if has_extension(&entry, &layout.entry_extensions) {
            return Err(user_error!(
                "'{}' sits directly in '{}'. Every test belongs to a group, so move it into one \
             (e.g. 'atomic/'): the layout is <kind>_tests/<group>/<test>.",
                display_relative_path(&entry),
                display_relative_path(&layout.root),
            ));
        }
        // Any other file at the kind root is a shared asset (`isf_test_image.png`,
        // the model kind's environment maps) or `mod.rs`.
    }
    Ok(tests)
}

fn tests_in_group(
    layout: &KindLayout,
    group_dir: &Path,
    group: &str,
) -> Result<Vec<DiscoveredTest>> {
    let mut tests = Vec::new();
    for entry in sorted_dir_entries(group_dir)? {
        if entry.is_dir() {
            tests.push(test_folder(layout, &entry, group)?);
        } else if has_extension(&entry, &layout.entry_extensions) {
            tests.push(DiscoveredTest {
                name: file_stem(&entry)?,
                group: group.to_owned(),
                entries: vec![entry],
                config: None,
            });
        } else if has_extension(&entry, &["json5"]) {
            return Err(user_error!(
                "'{}' sits directly in the group '{group}'. A test's variants live inside its own \
             folder as '{CONFIG_FILE_NAME}' - declaring variants gives a test a second file, \
             which makes it a folder named after itself.",
                display_relative_path(&entry),
            ));
        }
        // Any other file in a group folder is an asset shared by its tests.
    }
    Ok(tests)
}

/// Why the entry file's name is fixed rather than matching the folder, and why
/// each violation below is an error rather than a skipped test:
/// `151-Test Folder Layout.md`.
fn test_folder(layout: &KindLayout, dir: &Path, group: &str) -> Result<DiscoveredTest> {
    let name = dir_name(dir)?;

    let mut entry_files = Vec::new();
    collect_entry_files(layout, dir, &mut entry_files)?;

    if entry_files.is_empty() {
        // Naming the expected stem beats listing the allowed extensions: the model
        // kind accepts every format assimp can import, which is far too many to
        // put in a message.
        return Err(user_error!(
            "The test folder '{name}' holds no file that could be its entry file, expected at \
         least one named '{}.<ext>'. A folder in a group is a test, and a test has something \
         to render.",
            layout.entry_stem,
        ));
    }

    for entry in &entry_files {
        if entry.parent() != Some(dir) {
            return Err(user_error!(
                "'{}' sits in a subfolder of the test folder '{name}'. Assets may nest, but a \
             test may not contain another test - move it up beside '{name}' as its own test.",
                display_relative_path(entry),
            ));
        }

        let file_name = entry.file_name().unwrap_or_default().to_string_lossy();
        let expected_prefix = format!("{}.", layout.entry_stem);
        // We only check the prefix to support for certain file formats like Ogre that force .mesh.xml extensions
        if !file_name.starts_with(&expected_prefix) {
            return Err(user_error!(
                "The test folder '{name}' holds '{}', but a test folder's entry file is always \
             named '{}.<ext>'. The folder name is the test's identity; a fixed file name inside \
             it is what keeps a rename from having to touch two places.",
                display_relative_path(entry),
                layout.entry_stem,
            ));
        }
    }

    Ok(DiscoveredTest {
        entries: entry_files,
        name,
        group: group.to_owned(),
        config: Some(dir.join(CONFIG_FILE_NAME)),
    })
}

/// Entry files anywhere under a test folder, asset subfolders included - one
/// found down there is a test nested inside a test, which the caller rejects.
///
/// Companion files a kind pairs with its entry (ISF's `shader.vs`, looked up by
/// the entry's stem) are *not* checked here, because a misnamed one cannot pass
/// quietly anyway: if it mattered, the render changes and the snapshot says so
/// loudly (renaming `3d_rotate`'s to `3d_rotate.vs` drops it to SSIM 0.145, and an
/// ISF shader that needs varyings fails to compile outright); if it didn't matter,
/// the file is inert. Enumerating each kind's companion extensions here would buy
/// a slightly earlier message for that, and cost a config knob per kind.
fn collect_entry_files(
    layout: &KindLayout,
    dir: &Path,
    entry_files: &mut Vec<PathBuf>,
) -> Result<()> {
    for entry in sorted_dir_entries(dir)? {
        if entry.is_dir() {
            collect_entry_files(layout, &entry, entry_files)?;
        } else if has_extension(&entry, &layout.entry_extensions) {
            entry_files.push(entry);
        }
    }
    Ok(())
}

fn dir_name(dir: &Path) -> Result<String> {
    dir.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            user_error!(
                "Directory name is not valid UTF-8: '{}'",
                display_relative_path(dir)
            )
        })
}

fn file_stem(path: &Path) -> Result<String> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            user_error!(
                "File name is not valid UTF-8: '{}'",
                display_relative_path(path)
            )
        })
}
