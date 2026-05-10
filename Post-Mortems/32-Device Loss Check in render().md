# Device Loss Check in render()

*2026 March 15*

Extends `27-Wgpu Error Handling.md`.

## Problem

Running `space_is_the_place.fs` crashed the test app with a panic inside `create_buffer_init` -> `get_mapped_range` on an invalid buffer. The NVIDIA NVVM compiler fails on this shader, causing **device loss**. The existing device loss detection + recovery in `update()` didn't help because the test runner calls `render()` directly, bypassing `update()`.

Root cause: the test runner duplicated parts of `update()` (render + advance_one_frame) but missed the safety checks.

## Solution

Moved the device loss check + recovery from `update()` into `render()`. Both the editor (via `update()`) and the test runner (calling `render()` directly) are now protected. Also added uncaptured error checks at the start of `render()` (catches errors left over from a previous frame) and after `execute_graph()` (catches errors from the current frame).

Also protected `get_mapped_range` in `download_gpu_texture()` by checking the `map_async` callback result before calling it. This turns a potential panic into a `Result::Err`.

## Alternatives Considered

### Replace `create_buffer_init` with `create_buffer` + `queue.write_buffer` everywhere

- Pro: eliminates the `get_mapped_range` panic path entirely (errors route to uncaptured handler instead)
- Con: extra staging copy (CPU -> staging buffer -> GPU instead of CPU -> mapped GPU memory directly)
- Con: negligible for current 8-byte uniform buffers, but could matter for larger buffers in the future

We decided to keep `create_buffer_init` since the device loss check in `render()` prevents the panic in normal flow. If a panic-free path is ever needed for large buffers, you'd need `create_buffer(mapped_at_creation: true)` + error scope + device loss check before `get_mapped_range_mut()`.

## Notes

- The `create_buffer_init` gotcha is documented in `CLAUDE.md` under Gotchas
