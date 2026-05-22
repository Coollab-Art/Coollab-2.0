# ImageLibrary

*2026 February 27*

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
