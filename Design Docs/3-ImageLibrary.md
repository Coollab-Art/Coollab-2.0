# ImageLibrary

*2026-02-27*

## Problem

`RtnLoadImage` called `image::open()` every frame with no caching. If two LoadImage nodes referenced the same file, the image was loaded from disk twice. We needed centralized, deduplicated image loading with automatic cleanup.

## Design

`ImageLibrary` lives in `Runtime`, passed through `ExecutionContext` (same pattern as `TexturePool`). It caches `CpuImage` (`Arc<DynamicImage>`) keyed by canonicalized path. Eviction runs every 1s and removes entries unused for 10s with `Arc::strong_count == 1`.

A `version` field is included on each entry (currently always 0) for future hot-reload support.

## Alternatives Considered

### Where to put the ImageLibrary

|         | In Runtime                                                                                   | Static (`OnceLock<Mutex<...>>`)                                     |
| ------- | -------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| **Pro** | Consistent with TexturePool/Blackboard pattern. No Mutex needed (single-threaded). Testable. | Accessible from anywhere without threading through.                 |
| **Con** | Must be threaded through ExecutionContext.                                                   | First singleton in codebase. Mutex on every access. Harder to test. |

**Chose: In Runtime.** There's only one Runtime, so dedup is app-wide in practice. The user initially leaned towards static ("I think this can be a static object since we really want to reuse it across the whole application since it wouldn't ever make sense to load the same data twice") but agreed that Runtime-local achieves the same goal without the downsides.

## Deferred / Future Work

- **Hot-reload**: File watching + version bumping deferred to a follow-up. The `version` field and `version()` method are already in place. When a file changes on disk, `reload()` would re-load the image, bump the version, and the next frame would pick up the new data automatically (since nodes re-execute every frame). With persistent caching, the version would be used to invalidate cached node outputs.
- **Persistent node_outputs interaction**: Currently nodes re-execute every frame, so the library's dedup is the main win (avoid disk I/O). With persistent caching, the library's version number will drive cache invalidation for LoadImage nodes.
- **GPU texture caching across frames**: Currently `ImageData` is recreated each frame, so CPU->GPU upload happens each frame. With persistent node_outputs, `ImageData` will persist and `as_gpu_texture()` will be cached across frames too.
