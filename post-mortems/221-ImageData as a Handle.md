# ImageData as a Handle

*2026 November 7*

*Status: implemented - step 3c of the runtime execution-model redesign, with `220-Memory Budget.md`. Supersedes the per-image GPU cache of `23-ImageData and ImageLibrary.md`.*

An `ImageData` carried its CPU pixels and, behind a `Mutex`, every texture it had been uploaded as, shared by its clones. The uploads were invisible to the `CacheStore` and to any budget, two images of the same content uploaded twice, and a device loss had to drop CPU and GPU halves together. Now an image is a key and the one representation it was made as, and what else it is needed as lives in the store.

## Alternatives considered

**One representation held, the others store entries, vs. every representation evictable.** The plan wanted each representation - the CPU pixels, each texture - to be an entry evicted on its own. If none is held by the image, both may be evicted and the image is gone, unless it can be derived again outside the executor (decoding its source, reading the texture back), or the image is changed in place, which is the hidden mutex again. Holding what it was made as (`ImageContent::Cpu` or `Gpu`) and storing what is derived from it - the upload of a CPU image, under its key and format - gets the case the plan cared about through the executor instead: a decode is an op output, evicted like any other and run again if asked for, while its upload, a separate entry, can stay.

**Every image has a key.** An op's output takes its op's key and index (`GpuContext::output_key`); a resize, a copy, a flat color derive theirs from what they were made from; a capture of the screen, made from nothing a key can name, takes `Key::unique()`. The upload is found by that key, in the frame that made it (`FrameEncoder::held`) or in the store, so two images of one content share one upload, within a frame and across frames.

**An upload is published once its key is asked for in a second pull, vs. always.** A CPU image whose key changes every frame - a flat color driven by an animated variable, a video frame, the glyph atlas of animated text - would publish an upload every frame that nobody reads again, each holding a texture out of the free lists until a trim. It is the rule an op's output is published by (`219-Cache Store.md`), on the upload's key: the first pull keeps it for the frame only, a second pull asking for it uploads again and publishes (~~`CacheStore::was_uploaded_before`~~ `CacheStore::ask`, the table op outputs are published by too since `223-Step and Render.md`).

**A device loss keeps what lives on the CPU, vs. clearing the store whole.** With an upload its own entry, an entry either holds a GPU object or not (`Data::holds_gpu_objects`, an exhaustive match), and `CacheStore::forget_device` drops only the first kind, the memos and the free allocations: a decoded image, a file's bytes, a parsed font survive. A benchmark still wants cold caches, so `Runtime::clear_caches` (formerly `clear_gpu_caches`) drops everything.

**`resized` on the GPU when the image already is, vs. always on the CPU for a CPU image.** The old preference - the GPU when a texture was cached - is kept: a CPU image whose upload exists, in this frame or the store, resizes on the GPU, so an op that uploads before resizing still resizes on the GPU and the pixels do not move.
