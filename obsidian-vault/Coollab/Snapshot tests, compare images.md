Store screenshots and ensure shaders still compile and render the same as on the screenshot

## Follow-ups from [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md)

- `TestInput::UiGraph(PathBuf)` variant — once the [[IrGraph UI]] compiler lands, the test runner needs a third input source that compiles a `.ui-graph` file and feeds its `IrGraph` to the same per-test-case pipeline. Same `TestCase` JSON5 sidecar mechanism applies.
- `TestInput::SerializedGraph(PathBuf)` variant — for testing precompiled `OpSequenceDesc` blobs once [[Serialization]] / [[Marketplace]] land. The test runner's `Test` enum already accommodates a third variant; no further refactor needed.
- Mock fixtures for non-deterministic IO test sources, each designed when the corresponding test lands:
	- [[Video Player]] — committed test `.mp4` + ffmpeg deterministic frame seeking
	- [[Audio Input]] — synthetic buffer injection instead of real device (cpal stream stub?)
	- [[NDI]] — mock receiver providing a known frame
	- [[MIDI]] — queue injection

## Cross-platform determinism (see [132-Deterministic Blit](../../post-mortems/132-Deterministic%20Blit.md))

- Verify the regenerated refs on macOS — all refs were regenerated on Windows with the deterministic blit/mipmap pipeline (2026-07-29); the full suite must be run on the mac to confirm the renders now match cross-platform.
- `slit_scan` renders *structurally* differently on macOS vs Windows (old mac ref: white background + colorful line; Windows: gray background + green line, SSIM ~0) — this is NOT sampler noise, something else diverges (persistent buffer initialization? uninitialized texture contents?). The Windows render is now the committed ref; investigate if the mac run still fails on it.
- Remaining known nondeterminism source: ISF shaders sampling with `sampler_cache` hardware samplers (`IMG_NORM_PIXEL` etc. with Linear filter). The deterministic suite works around it with manual bilinear in the test shaders; should the ISF compiler generate deterministic sampling instead?

