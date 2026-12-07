//! Which reference files *should* exist, whether the ones that do can be used,
//! and what to do about ones that shouldn't. The naming contract itself lives on
//! `TestDef`.
//!
//! The *set* checks match on the **stem**, never the file name: a test's
//! extension follows what its graph outputs (`.png` for an image, `.txt` for a
//! string), and that is only knowable by building the test's node - which these
//! checks run over every test without doing, since building one can mean a
//! multi-second model import. See `159-Text Snapshot Tests.md`.

use crate::Result;
use crate::fs::{display_path, has_extension, remove_files_if, sorted_dir_entries};
use crate::test_definition::{TestDef, TestOutput};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use utils::{ResultExt, user_error};

/// Every reference file stem (inside `def.ref_dir()`) this test's current
/// variants and frames call for.
pub fn expected_ref_file_stems(def: &TestDef) -> HashSet<String> {
    expected_refs(def)
        .map(|(variant_index, frame)| def.ref_file_stem(variant_index, Some(frame)))
        .collect()
}

/// The `(variant_index, frame)` of every reference this test's current variants
/// and frames call for: none for a checked test, which compares nothing.
fn expected_refs(def: &TestDef) -> impl Iterator<Item = (usize, u32)> + '_ {
    let compared: &[_] = match def.check {
        None => &def.variants,
        Some(_) => &[],
    };
    compared
        .iter()
        .enumerate()
        .flat_map(|(variant_index, variant)| {
            variant
                .clock
                .frames()
                .iter()
                .map(move |&frame| (variant_index, frame))
        })
}

/// Whether a reference can be read back, which is not the same as it existing -
/// the two disagree on a truncated or corrupt file. An *empty* `.txt` is a
/// legitimate snapshot, so emptiness stays usable, and so does a `.csv`'s. Must
/// accept exactly what the comparison accepts, or the two deadlock;
/// `158-Test Sources.md` says why.
pub fn reference_is_usable(path: &Path, output: TestOutput) -> bool {
    match output {
        // Header only - enough to tell a damaged PNG from a decodable one, without
        // paying a full decode for every reference of every test.
        TestOutput::Image => image::image_dimensions(path).is_ok(),
        TestOutput::Text | TestOutput::Table => std::fs::read_to_string(path).is_ok(),
    }
}

/// Deletes this test's refs whose variant/frame no longer exists, so removed
/// variants don't linger. Valid refs are untouched. The per-test twin of
/// `verify_no_orphan_references`, which alone can catch a *renamed* test.
pub fn remove_stale_references(test: &TestDef, reference_dir: &Path) {
    let expected = expected_ref_file_stems(test);
    remove_files_if(&reference_dir.join(test.ref_dir()), |file_name| {
        file_name.to_str().is_some_and(|file_name| {
            test.is_ref_file(file_name) && !expected.contains(file_stem(file_name))
        })
    });
}

/// Deletes the reference this test would have written under its *other* output
/// kinds, so a test that switches from an image to a string (or back) doesn't
/// leave the old file behind for orphan detection to trip over later. Called
/// when writing a reference, which is the first moment the kind is known.
pub fn remove_reference_of_other_kind(
    reference_path: &Path,
    output: TestOutput,
    verbose: bool,
) -> Result<()> {
    for extension in TestOutput::every_extension() {
        if extension == output.extension() {
            continue;
        }
        let other = reference_path.with_extension(extension);
        if !other.exists() {
            continue;
        }
        std::fs::remove_file(&other)
            .with_context(|| format!("Failed to delete '{}'", display_path(&other)))?;
        if verbose {
            println!("  Removed the previous reference: {}", display_path(&other));
        }
    }
    Ok(())
}

/// Errors when `reference_dir` holds a reference file that no test asks for -
/// anywhere in its tree, so a file at the wrong level (e.g. a flat leftover at
/// the root) is an orphan too.
///
/// Must be given **every** test, not the filtered set, or a `--group core` run
/// would call every other group's references orphaned.
///
/// This is the only check that catches a reference left behind by a *renamed or
/// deleted test or group*: a per-test check can only ask "are there files matching
/// me that I no longer expect", and a file whose group folder no longer matches any
/// test belongs to no test at all, so nobody claims it and nobody complains.
pub fn verify_no_orphan_references(all_tests: &[TestDef], reference_dir: &Path) -> Result<()> {
    let expected: HashSet<PathBuf> = all_tests
        .iter()
        .flat_map(|def| {
            expected_refs(def).map(move |(variant_index, frame)| {
                def.ref_file_path_stem(variant_index, Some(frame))
            })
        })
        .collect();

    let mut orphans: Vec<String> = Vec::new();
    collect_orphans(reference_dir, Path::new(""), &expected, &mut orphans)?;

    if orphans.is_empty() {
        return Ok(());
    }
    orphans.sort();
    Err(user_error!(
        "'{}' holds {} reference file(s) that no test asks for. A variant, test or group was \
     renamed or removed without its references following. Delete them (or `git mv` them to \
     the path the test now expects):\n{}",
        reference_dir.display(),
        orphans.len(),
        orphans
            .iter()
            .map(|name| format!("  {name}"))
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

/// Walks `dir` recursively (`relative_dir` is its path relative to the refs
/// root), pushing every reference file whose relative path *stem* is not in
/// `expected`. Anything that isn't a reference file is the directory's own
/// business (a README, say).
fn collect_orphans(
    dir: &Path,
    relative_dir: &Path,
    expected: &HashSet<PathBuf>,
    orphans: &mut Vec<String>,
) -> Result<()> {
    for entry in sorted_dir_entries(dir)? {
        let Some(file_name) = entry.file_name() else {
            continue;
        };
        let relative = relative_dir.join(file_name);
        if entry.is_dir() {
            collect_orphans(&entry, &relative, expected, orphans)?;
        } else if has_extension(&entry, &TestOutput::every_extension())
            && !expected.contains(&relative.with_extension(""))
        {
            orphans.push(display_path(&relative));
        }
    }
    Ok(())
}

/// A file name without its extension. `TestDef::is_ref_file` accepts either
/// form, but a set of stems has to be queried with one.
fn file_stem(file_name: &str) -> &str {
    file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--create-refs`' whole ability to repair a set rests on a damaged PNG being
    /// distinguishable from a valid one *without* decoding it, which is a property
    /// of the `image` crate rather than of our code - hence pinned here. And on an
    /// empty text snapshot staying legal, which is a property of ours.
    #[test]
    fn a_damaged_reference_is_not_usable() {
        let dir = std::env::temp_dir().join(format!("coollab-refs-{}", std::process::id()));
        utils::create_folder(&dir).unwrap();

        let absent = dir.join("absent.png");
        assert!(!reference_is_usable(&absent, TestOutput::Image));
        assert!(!reference_is_usable(&absent, TestOutput::Text));

        let truncated = dir.join("truncated.png");
        std::fs::write(&truncated, []).unwrap();
        assert!(!reference_is_usable(&truncated, TestOutput::Image));

        let valid = dir.join("valid.png");
        image::RgbaImage::new(2, 2).save(&valid).unwrap();
        assert!(reference_is_usable(&valid, TestOutput::Image));

        // An empty snapshot is a legitimate one - a graph may well output "".
        let empty_text = dir.join("empty.txt");
        std::fs::write(&empty_text, []).unwrap();
        assert!(reference_is_usable(&empty_text, TestOutput::Text));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
