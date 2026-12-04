# UI Thread Guard

*2026 December 4*

`guidelines/GENERAL.md` forbids slow work on the UI thread, and nothing checked it: a rule's reflection had sat there unnoticed since 4b (`319-Rule Reflection on a Task.md`). Step 4b3 added the check.

## Alternatives considered

**One guard at the entry of slow work, vs a counter per operation.** The first implementation counted the rules reflected on the calling thread, in a test-only thread-local, so one test could assert none was reflected on the UI thread. That guards one operation, and nothing stopped the next naga validation or file read from landing there. Now the app marks its UI thread (`utils::UiThreadScope`) and slow work asserts it is elsewhere, in a debug build (`utils::debug_assert_off_ui_thread`): reflecting a rule (`ParticleRule::reflect`), validating WGSL (`compiler`'s `parse_validated_wgsl`), reading a file (`utils::read_file`). Every editor test exercises it. A `debug_assert` rather than an error: it is an invariant of our own code, and a release build pays nothing.

**The window holding the scope for its life, vs a scope per frame phase.** The first fix entered a scope in each frame phase and in `apply_library_reload`, the last only because a test calls it directly; painting and shutting down ran outside any. `EditorWindow` now holds one from the moment the editor is made, so startup's GPU and library loading stay outside it. A test thread does slow work of its own outside frames (its helpers reflect rules with naga while an editor lives), so the test harness enters a scope around each frame and each call standing in for the UI, not for the editor's life.

**A filter's condition validated once per WGSL, still on the UI thread, vs moved to the compile's task now.** The guard caught one existing case: deriving a particle scene leaves out the filters whose condition does not compile, validating each with naga, on the UI thread, at every conflict-resolution step. Moving it onto the compile's task changes where a filter's error is reported, more than this step should carry, so the validation is memoized by its WGSL (a `RecentCache` of 64) and runs once per distinct condition, through an escape hatch beside the guarded function (`parse_validated_wgsl_on_any_thread`), with a `TODO(Tasks)` to remove it.
