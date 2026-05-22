# Choosing interpolation mode

*2026 March 8*

## Problem

Persistent buffers store computed state that gets read back each frame. Bilinear sampling causes progressive blurriness (e.g. `video_snake.fs` images blur as the snake advances, same for `slit_scan.fs`). This is not a precision issue (moving to 16-bit float textures did not fix it) - it's caused by interpolation when re-reading the buffer.

The ISF spec has no `FILTER` property, so there's no standard way for an ISF to request nearest-neighbor filtering.

## Decision

The compiler chooses the `FilterMode` for each texture and passes it through `Texture2dDesc.filter` to the runtime:
- **Persistent buffers rendered at RENDERSIZE** -> `Nearest` (pixel-exact readback, no interpolation artifacts)
- **Everything else** (input images, transient buffers, persistent buffers with custom size) -> `Linear`