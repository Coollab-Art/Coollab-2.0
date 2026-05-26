Override references for shaders that render differently on lavapipe (software
Vulkan in CI) than on dev GPUs. The CI test step looks here first and falls
back to `../refs/` for everything else, so the contents of this folder double
as documentation of "shaders that aren't deterministic across renderers".

## Adding or refreshing an entry

When a snapshot test fails in CI because it drifts on lavapipe:

1. Download the `snapshot-diffs` artifact from the failed workflow run.
2. Eyeball the relevant `<stem>_t<i>_f<f>_new.png` to confirm the lavapipe
   output looks correct (just different from the dev-GPU ref).
3. Copy it into this folder, renaming to drop the `_new` suffix:
   `<stem>_t<i>_f<f>_new.png` -> `<stem>_t<i>_f<f>.png`.
4. Commit + push. CI now passes for that shader, and the file in here serves
   as the documentation that this shader is renderer-dependent.

If a shader's local output legitimately changes (we update `../refs/`) and
the lavapipe version drifts again, just repeat the steps above to refresh the
override entry.
