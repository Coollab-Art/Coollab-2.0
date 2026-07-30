Store screenshots and ensure shaders still compile and render the same as on the screenshot

## Follow-ups from [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md)

- `TestInput::UiGraph(PathBuf)` variant — once the [[IrGraph UI]] compiler lands, the test runner needs a third input source that compiles a `.ui-graph` file and feeds its `IrGraph` to the same per-test-case pipeline. Same `TestCase` JSON5 sidecar mechanism applies.
- `TestInput::SerializedGraph(PathBuf)` variant — for testing precompiled `OpSequenceDesc` blobs once [[Serialization]] / [[Marketplace]] land. The test runner's `Test` enum already accommodates a third variant; no further refactor needed.
- Mock fixtures for non-deterministic IO test sources, each designed when the corresponding test lands:
	- [[Video Player]] — committed test `.mp4` + ffmpeg deterministic frame seeking
	- [[Audio Input]] — synthetic buffer injection instead of real device (cpal stream stub?)
	- [[NDI]] — mock receiver providing a known frame
	- [[MIDI]] — queue injection

## Cross-platform determinism (see [132-Texture Sampling and VVISF Parity](../../post-mortems/132-Texture%20Sampling%20and%20VVISF%20Parity.md))

- Verify the regenerated refs on macOS — all refs were regenerated on Windows (2026-07-29) with the deterministic blitter plus VVISF-parity ISF sampling (hardware, mip 0 only). The full suite must be run on the mac to see what still diverges.
- `slit_scan` renders *structurally* differently on macOS vs Windows (old mac ref: white background + colorful line; Windows: gray background + green line, SSIM ~0) — this is NOT sampler noise, something else diverges (persistent buffer initialization? uninitialized texture contents?). The Windows render is now the committed ref; investigate if the mac run still fails on it.
- Auditing test shaders for integer-boundary fragility — `game_of_life.fs` compared a sum of sampled 0/1 cells against exact integers, which any filtering change flips; it now uses midpoints (1.5/2.5/3.5). Other feedback/counting shaders may have the same latent knife-edge, and it looks like cross-platform nondeterminism when it's really shader arithmetic. Worth a sweep of the shaders that threshold sampled values.
- The Conway-rule verifier used to prove which sampling version was correct lives only in this session's scratchpad. If CA-style tests keep causing trouble, a small "verify the simulation obeys its own rules" checker beats snapshot diffing, since it validates behaviour instead of pinning pixels.
- Remaining known nondeterminism sources, both unfixable in general: transcendental accuracy (GLSL/WGSL specify only bounds for `sin`/`pow`/`exp`) and driver multiply-add contraction. Don't chase bit-exactness; chase "no visible difference and no threshold flips".

