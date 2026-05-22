# IMPORTED Image Sampling

*2026 May 18*

## Decision

ISF `IMPORTED` images sample 1:1 in UV space (plain `add_texture_2d`), matching VVISFKit / the official ISF preview website. The `add_texture_2d_letterboxed` helper and its `_coollab_letterbox_uv_` GLSL emitter in [src/packages/compiler/src/compile_isf.rs](../src/packages/compiler/src/compile_isf.rs) are kept in place under `#[allow(dead_code)]` as a latent capability — no caller wires them up.

Reverted from the previous state where `add_image_node` (the helper that builds the `LoadImage` runtime node for each IMPORTED entry) used `add_texture_2d_letterboxed`, which made `IMG_NORM_PIXEL(importedImage, coord)` letterbox the source into RENDERSIZE with `vec4(0.0)` outside its native aspect rect.

## Why

The snapshot test suite ([src/apps/tests/](../src/apps/tests/)) exists to validate that shaders render the same as VVISFKit's preview. VVISFKit's `IMG_NORM_PIXEL(importedImage, coord)` samples at `coord` in [0,1]² directly — no aspect-ratio remap. Letterboxing diverged from that, which is the opposite of what the suite is for.

The original motivation for the letterbox helper (`66-Video Playback Node.md` letterboxing section) was video at arbitrary aspect ratios. Video does not actually flow through this code path: it uses `RtnVideoPlayer` / `RtnResizeToRenderSize` with blit-time `letterbox_rect`. A static `.png` from ISF `IMPORTED` is not video, so the original justification didn't apply to the call site the helper was wired into.

After the revert, the helper has zero consumers. ISF named INPUTS (`inputImage`, `iChannel0`, etc.) and PASSES buffers were already using plain `add_texture_2d`; only `add_image_node` (IMPORTED) was on the letterboxed path.

## Alternatives considered

- **Delete the letterboxed helper entirely.** Rejected: a future shader-author opt-in (per-IMPORTED metadata flag, or a dedicated runtime node) is plausible, and the helper is well-isolated. Cost of keeping it is one `#[allow(dead_code)]` and a doc comment.
- **Per-IMPORTED metadata flag** (e.g. `"LETTERBOX": true` in the IMPORTED entry) as an opt-in. Deferred — no shader currently asks for it, and adding the metadata surface before the use case lands would be speculative.
- **Dedicated `RtnLetterboxImage` node** wrapping a `LoadImage`. Deferred — same reason.
