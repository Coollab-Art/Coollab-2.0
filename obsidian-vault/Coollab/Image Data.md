The [[Runtime]]'s image type - optional CPU + GPU representations, with lazy GPU upload and per-format GPU caching.

## Generalize the CPU side to hold raw/typed buffers (zero-copy, lazy)

- Today the CPU representation is `Option<CpuImage>` where `CpuImage(Arc<image::DynamicImage>)` - u8-backed, can't hold R32Float or other raw/typed buffers.
- Because of this, `HirColumnsToImage` (see [111-Audio as Image Node](../../post-mortems/111-Audio%20as%20Image%20Node.md)) produces a GPU-backed `ImageData` *eagerly* (uploads at op execution) and does one CPU->CPU repack (its columns, one `BufferData` each -> contiguous `Vec<u8>`) before upload.
- If the CPU side could carry a raw/typed buffer (a "pending upload source" abstraction) with lazy GPU upload:
	- `HirColumnsToImage` of a single column becomes a zero-copy, lazy Arc-move
	- `OpColumnsToImage`'s bespoke upload/layout becomes just one such CPU source
	- both `image::DynamicImage` and buffer columns become CPU sources that upload lazily
- This is the "generic lazy-eval vs eager" refactor. The node's interface (buffer in, image out) is identical either way, so the current small version doesn't block it.
- Related: [[Color Spaces]] - `ImageData` forcing a `ColorSpace` onto non-color formats is a sibling wart of the same model.

## Design friction, from step 11b13 of the functions plan (alpha forwarding)

- `ImageSpan` has no notion of an opaque image: an `Outside::Transparent` span on an ImageData of colours without alpha contradicts its type, so each reader infers it from the data type (`ImageAlpha` in `compiler`'s `function_shader/sample.rs`) and reads opaque black past the extent (`357-Alpha Forwarding.md`). Should the span say what an opaque image is outside its region, decided once where the span is set rather than by every sampler?
