//! Which reference images *should* exist, and what to do about ones that
//! shouldn't. The naming contract itself lives on `TestDef`.

use crate::Result;
use crate::test_definition::TestDef;
use std::collections::HashSet;
use std::path::Path;

/// Every reference file name this test's current cases and frames call for.
pub fn expected_ref_file_names(def: &TestDef) -> HashSet<String> {
    def.test_cases
        .iter()
        .enumerate()
        .flat_map(|(case_index, test_case)| {
            test_case
                .frames
                .iter()
                .map(move |&frame| format!("{}.png", def.ref_file_name(case_index, Some(frame))))
        })
        .collect()
}

/// Errors when `reference_dir` holds a `.png` that no test asks for.
///
/// Must be given **every** test, not the filtered set, or a `--folder core` run
/// would call every other group's references orphaned.
///
/// This is the only check that catches a reference left behind by a *renamed or
/// deleted test or group*: a per-test check can only ask "are there files matching
/// me that I no longer expect", and a file whose group no longer exists matches no
/// test at all, so nobody claims it and nobody complains.
pub fn verify_no_orphan_references(all_tests: &[TestDef], reference_dir: &Path) -> Result<()> {
    let expected: HashSet<String> = all_tests.iter().flat_map(expected_ref_file_names).collect();

    let entries = std::fs::read_dir(reference_dir).map_err(|e| {
        format!(
            "Failed to read the reference directory '{}': {e}",
            reference_dir.display()
        )
    })?;

    let mut orphans: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            // Anything that isn't a reference image is the directory's own business
            // (a README, say).
            let is_orphan = name.ends_with(".png") && !expected.contains(&name);
            is_orphan.then_some(name)
        })
        .collect();

    if orphans.is_empty() {
        return Ok(());
    }
    orphans.sort();
    Err(format!(
        "'{}' holds {} reference image(s) that no test asks for. A test case, test or group was \
         renamed or removed without its references following. Delete them (or `git mv` them to \
         the name the test now expects):\n{}",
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
