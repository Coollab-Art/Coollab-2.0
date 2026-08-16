//! Which reference images *should* exist, and what to do about ones that
//! shouldn't. The naming contract itself lives on `TestDef`.

use crate::Result;
use crate::fs::{display_path, has_extension, remove_files_if, sorted_dir_entries};
use crate::test_definition::TestDef;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Every reference file name (inside `def.ref_dir()`) this test's current
/// variants and frames call for.
pub fn expected_ref_file_names(def: &TestDef) -> HashSet<String> {
    expected_refs(def)
        .map(|(variant_index, frame)| def.ref_file_name(variant_index, Some(frame)))
        .collect()
}

/// The `(variant_index, frame)` of every reference this test's current variants
/// and frames call for.
fn expected_refs(def: &TestDef) -> impl Iterator<Item = (usize, u32)> + '_ {
    def.variants
        .iter()
        .enumerate()
        .flat_map(|(variant_index, variant)| {
            variant
                .frames
                .iter()
                .map(move |&frame| (variant_index, frame))
        })
}

/// Deletes this test's refs whose variant/frame no longer exists, so removed
/// variants don't linger. Valid refs are untouched. The per-test twin of
/// `verify_no_orphan_references`, which alone can catch a *renamed* test.
pub fn remove_stale_references(test: &TestDef, reference_dir: &Path) {
    let expected = expected_ref_file_names(test);
    remove_files_if(&reference_dir.join(test.ref_dir()), |file_name| {
        file_name
            .to_str()
            .is_some_and(|file_name| test.is_ref_file(file_name) && !expected.contains(file_name))
    });
}

/// Errors when `reference_dir` holds a `.png` that no test asks for - anywhere in
/// its tree, so a file at the wrong level (e.g. a flat leftover at the root) is an
/// orphan too.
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
            expected_refs(def)
                .map(move |(variant_index, frame)| def.ref_file_path(variant_index, Some(frame)))
        })
        .collect();

    let mut orphans: Vec<String> = Vec::new();
    collect_orphans(reference_dir, Path::new(""), &expected, &mut orphans)?;

    if orphans.is_empty() {
        return Ok(());
    }
    orphans.sort();
    Err(format!(
        "'{}' holds {} reference image(s) that no test asks for. A variant, test or group was \
         renamed or removed without its references following. Delete them (or `git mv` them to \
         the path the test now expects):\n{}",
        reference_dir.display(),
        orphans.len(),
        orphans
            .iter()
            .map(|name| format!("  {name}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
    .into())
}

/// Walks `dir` recursively (`relative_dir` is its path relative to the refs
/// root), pushing every `.png` whose relative path is not in `expected`.
/// Anything that isn't a reference image is the directory's own business (a
/// README, say).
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
        } else if has_extension(&entry, &["png"]) && !expected.contains(&relative) {
            orphans.push(display_path(&relative));
        }
    }
    Ok(())
}
