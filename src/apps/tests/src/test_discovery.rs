//! Finds the file-based kinds' tests on disk (ISF, Shadertoy, models) and
//! enforces the layout every kind shares:
//!
//! ```text
//! src/<kind>_tests/
//!   <shared assets, mod.rs>          kind-wide, not tests
//!   <group>/
//!     <test_name>.<ext>              single-file test: the name carries identity
//!     <test_name>/                   2+ file test: the folder carries identity
//!       <fixed entry name>.<ext>     `shader.fs`, `model.gltf`, ...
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
//! A test folder's *assets* may nest, because upstream glTF models ship their
//! textures in a subfolder and reference them by relative URI - flattening those
//! would mean carrying local edits to vendored files. What stays forbidden is a
//! test inside a test, which is why the entry-file search looks through asset
//! subfolders instead of ignoring them.

use crate::Result;
use crate::load_test_cases::load_test_cases;
use crate::test_definition::TestCase;
use std::path::{Path, PathBuf};

/// Fixed name of a test folder's sidecar, in every kind.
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
    /// The file to compile: the `.fs` / `.frag` / model file.
    pub entry: PathBuf,
    /// The test's name: its folder's name, or the file's stem when single-file.
    pub name: String,
    /// The group it lives in - `TestDef::folder`, and what `--folder` matches.
    pub folder: String,
    /// Where this test's cases would be declared. `None` for a single-file test,
    /// which cannot have any.
    config: Option<PathBuf>,
}

impl DiscoveredTest {
    /// Cases from the test's `config.json5`, or the single default case when it
    /// declares none. Loaded eagerly at discovery so a malformed file surfaces
    /// there rather than mid-run.
    pub fn load_test_cases(&self) -> Result<Vec<TestCase>> {
        let Some(config) = &self.config else {
            return Ok(vec![TestCase::default()]);
        };
        load_test_cases(config)
            .map_err(|e| format!("Failed to load '{CONFIG_FILE_NAME}': {e}").into())
    }
}

/// Every test under `layout.root`. Errors when the layout above is violated, rather
/// than silently skipping the offending test.
pub fn discover_tests(layout: &KindLayout) -> Result<Vec<DiscoveredTest>> {
    if !layout.root.is_dir() {
        return Err(format!("'{}' does not exist.", display_relative_path(&layout.root),).into());
    }

    let mut tests = Vec::new();
    for entry in sorted_dir_entries(&layout.root)? {
        if entry.is_dir() {
            let folder = dir_name(&entry)?;
            tests.extend(tests_in_group(layout, &entry, &folder)?);
        } else if has_extension(&entry, &layout.entry_extensions) {
            return Err(format!(
                "'{}' sits directly in '{}'. Every test belongs to a group, so move it into one \
                 (e.g. 'atomic/'): the layout is <kind>_tests/<group>/<test>.",
                display_relative_path(&entry),
                display_relative_path(&layout.root),
            )
            .into());
        }
        // Any other file at the kind root is a shared asset (`isf_test_image.png`,
        // the model kind's environment maps) or `mod.rs`.
    }
    Ok(tests)
}

fn tests_in_group(
    layout: &KindLayout,
    group_dir: &Path,
    folder: &str,
) -> Result<Vec<DiscoveredTest>> {
    let mut tests = Vec::new();
    for entry in sorted_dir_entries(group_dir)? {
        if entry.is_dir() {
            tests.push(test_folder(layout, &entry, folder)?);
        } else if has_extension(&entry, &layout.entry_extensions) {
            tests.push(DiscoveredTest {
                name: file_stem(&entry)?,
                folder: folder.to_owned(),
                entry,
                config: None,
            });
        } else if has_extension(&entry, &["json5"]) {
            return Err(format!(
                "'{}' sits directly in the group '{folder}'. A test's cases live inside its own \
                 folder as '{CONFIG_FILE_NAME}' - declaring cases gives a test a second file, \
                 which makes it a folder named after itself.",
                display_relative_path(&entry),
            )
            .into());
        }
        // Any other file in a group folder is an asset shared by its tests.
    }
    Ok(tests)
}

/// Why the entry file's name is fixed rather than matching the folder, and why
/// each violation below is an error rather than a skipped test:
/// `151-Test Folder Layout.md`.
fn test_folder(layout: &KindLayout, dir: &Path, folder: &str) -> Result<DiscoveredTest> {
    let name = dir_name(dir)?;

    let mut entry_files = Vec::new();
    collect_entry_files(layout, dir, &mut entry_files)?;

    let [entry] = entry_files.as_slice() else {
        // Naming the candidates beats listing the allowed extensions: the model
        // kind accepts every format assimp can import, which is far too many to
        // put in a message.
        let found: Vec<String> = entry_files
            .iter()
            .map(|path| display_relative_path(path))
            .collect();
        return Err(format!(
            "The test folder '{name}' holds {} files that could be its entry file{}, expected \
             exactly one named '{}.<ext>'. One folder is one test.",
            entry_files.len(),
            if found.is_empty() {
                String::new()
            } else {
                format!(" ({})", found.join(", "))
            },
            layout.entry_stem,
        )
        .into());
    };

    if entry.parent() != Some(dir) {
        return Err(format!(
            "'{}' sits in a subfolder of the test folder '{name}'. Assets may nest, but a test \
             may not contain another test - move it up beside '{name}' as its own test.",
            display_relative_path(entry),
        )
        .into());
    }

    if file_stem(entry)? != layout.entry_stem {
        return Err(format!(
            "The test folder '{name}' holds '{}', but a test folder's entry file is always named \
             '{}.{}'. The folder name is the test's identity; a fixed file name inside it is what \
             keeps a rename from having to touch two places.",
            display_relative_path(entry),
            layout.entry_stem,
            extension(entry).unwrap_or_default(),
        )
        .into());
    }

    Ok(DiscoveredTest {
        entry: entry.clone(),
        name,
        folder: folder.to_owned(),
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

/// Sorted so discovery order - and therefore any error we report - doesn't
/// depend on the filesystem's whim.
fn sorted_dir_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("Failed to read '{}': {e}", display_relative_path(dir)))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|e| format!("Failed to read '{}': {e}", display_relative_path(dir)))?;
        // Skip .DS_Store and friends.
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        paths.push(entry.path());
    }
    paths.sort();
    Ok(paths)
}

fn has_extension(path: &Path, extensions: &[impl AsRef<str>]) -> bool {
    extension(path).is_some_and(|ext| extensions.iter().any(|allowed| allowed.as_ref() == ext))
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
}

fn dir_name(dir: &Path) -> Result<String> {
    dir.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "Directory name is not valid UTF-8: '{}'",
                display_relative_path(dir)
            )
            .into()
        })
}

fn file_stem(path: &Path) -> Result<String> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "File name is not valid UTF-8: '{}'",
                display_relative_path(path)
            )
            .into()
        })
}

/// Path as shown in an error message: relative to the crate root when possible,
/// with `/` separators, so a message reads the way the docs write these paths
/// rather than quoting an absolute one with Windows' backslashes mixed in.
fn display_relative_path(path: &Path) -> String {
    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
}
