Store screenshots and ensure shaders still compile and render the same as on the screenshot

## Follow-ups from [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md)

- `TestInput::UiGraph(PathBuf)` variant - once the [[IrGraph UI]] compiler lands, the test runner needs a third input source that compiles a `.ui-graph` file and feeds its `IrGraph` to the same per-variant pipeline. Same `Variant` JSON5 config mechanism applies.
- `TestInput::SerializedGraph(PathBuf)` variant - for testing precompiled `DataFunction` blobs once [[Serialization]] / [[Marketplace]] land. The test runner's `Test` enum already accommodates a third variant; no further refactor needed.
- Mock fixtures for non-deterministic IO test sources, each designed when the corresponding test lands:
	- [[Video Player]] - committed test `.mp4` + ffmpeg deterministic frame seeking
	- [[Audio Input]] - synthetic buffer injection instead of real device (cpal stream stub?)
	- [[NDI]] - mock receiver providing a known frame
	- [[MIDI]] - queue injection

- Tests in a run share one wgpu device, so one test's GPU error can be reported as another test's failure - see [[Test Isolation]]
- **A setting baked at construction cannot be a variant, so each value is a test folder of its own, each copying the scene's builder**, since helpers are never shared between test files: `particles/pile`, `pile_in_one_pass` and `pile_of_boxes` are one scene of 150 lines three times, differing by the particles' shape and the iterations of a rule ([[Particle]]). A variant setting a compile-time input of the root - recompiling per variant, each with its own reference - would make them one test of three variants?

## Speed of the tests app itself

- The harness, not the runtime, dominates a short group: samply on `--group atomic` (profiling build, RTX 2060) put 25% of the main thread in `Runtime::new_headless`, about 14% in decoding the PNG references (`fdeflate`, `png::filter::unfilter`) and about 13% in the SSIM comparison. Look at it in the profiling pass ([[Benchmarking]]):
	- Decode the references on Cpu tasks while the GPU renders, instead of inline?
	- An exact byte comparison before SSIM, which a passing test almost always satisfies?
	- Is device creation a fixed cost we can't avoid, or does something in `new_headless` (adapter enumeration, the memory budget query) take longer than it should?

- Open (4e review, raised with the user): `guidelines/testing.md` says test helpers are never shared between test files, yet the `bricks`, `particles` and `plots` groups of `coollab_tests` share helpers in their group's `mod.rs` (`shipped_brick` in `coollab_tests/mod.rs`, `three_aligned`, `TableParticles`). An exception for group-level helpers written into the guideline, or the helpers inlined?
