# Test Runner Tmp Cleanup

*2026 July 12*

The test runner used to wipe `apps/tests/tmp/` entirely at startup. That unpins any tmp image kept open/pinned in VSCode, even when the very same image gets recreated every run (the dev's actual workflow while iterating on a failing test: pin the `-new.png`, rerun, watch it change). This session inverted the scheme: tmp is left intact at startup, `run_tests` records every file it writes into tmp and returns that set alongside the summary, and `main` deletes the stale rest *after* the run. A recreated file keeps existing on disk the whole time, so editor pins survive. As a prerequisite, the scattered `std::process::exit()` calls were converted to `Result` flowing into `main` (now a thin `ExitCode` wrapper around `run()`), since an early exit would have skipped the end-of-run cleanup.

## Alternatives considered

**Post-run stale deletion (chosen) vs startup wipe.** The startup wipe is simpler and self-healing, but it deletes and recreates files that the run regenerates identically, which breaks the pin-an-image-and-rerun workflow. Don't "simplify" back to a startup wipe - the whole point is that a file recreated every run is never deleted in between.

**Explicit tracking (chosen) vs mtime heuristics.** "Delete tmp files older than run start" needs no threading, but it's an implicit proxy - clock changes or other tools touching files could confuse it. The write sites are only three (`save_preview`, and the `-new.png`/`-reference.png` pair in `compare_with_reference`), so threading a `&mut HashSet<OsString>` through `run_test` -> `run_single_test_case` is cheap and exact.

**Global stale cleanup (chosen) vs per-test scoping.** Per-test scoping (only delete stale files belonging to tests that *ran*, via `TestDef::is_ref_file`) would let a pinned image of test X survive a `--file Y` run. The user chose global anyway - simpler, tmp never accumulates junk from deleted tests - accepting that a filtered run unpins other tests' images.

**Compare file names, not canonicalized paths.** Canonicalizing before comparison was proposed as "safer" and rejected: on Windows `std::fs::canonicalize` returns `\\?\`-prefixed paths, so mixing canonicalized and plain paths would *break* the comparison it's meant to protect, and it's a fallible syscall per file. tmp is flat, so comparing `entry.file_name()` against the recorded names sidesteps path representation entirely.

**Cleanup in every run mode, `UpdateRefs` included.** The old wipe was skipped in `UpdateRefs` mode (tmp as manual review queue), and `run_test` separately pruned each test's tmp diffs there via `remove_reference_files(config.tmp_dir, ...)`. Both special cases were dropped: a `--update-refs` run overwrites the refs the tmp diffs were made against, so the diffs are obsolete anyway and the unconditional post-run cleanup covers them. The `reference_dir` pruning call stays - it removes stale *reference* images, unrelated to tmp.

**`--help` keeps `process::exit(0)`.** The one surviving exit: it's a success path with nothing pending to clean up, and returning it through `Result` would force a "help was requested" state (`Result<Option<Args>>`) through `main` for no benefit.

**Stale-ref wipe: delete only the orphans, in both write modes.** Both `UpdateRefs` and `CreateMissingRefs` now delete refs that match the test's naming pattern but aren't in the current expected set (`expected_ref_file_names`), so a removed test case's ref doesn't linger. The tempting shortcut - "delete *all* the test's refs, then let the run recreate them" (what `UpdateRefs` did before) - must NOT be extended to `CreateMissingRefs`: that mode deliberately skips refs that already exist, so wiping-all-then-creating would regenerate every ref and silently turn it into `UpdateRefs`. Deleting only the orphans is correct for both: `UpdateRefs` overwrites the survivors anyway, `CreateMissingRefs` leaves them untouched.
