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
- **A setting baked at construction cannot be a variant, so each value is a test folder of its own**: `particles/pile`, `pile_in_one_pass` and `pile_of_boxes` are one scene differing by the particles' shape and the iterations of a rule ([[Particle]]). A variant setting a compile-time input of the root - recompiling per variant, each with its own reference - would make them one test of three variants?
- **A reference is named per variant, not per test function**, so two test functions of one folder sharing a variant name share one reference: `colored_past_an_image`'s hand-filtered and hardware-filtered tests compare to the same image, which works only because the two filters agree within 1/255 (step 6b, `328-Regions.md`). A reference keyed by the function too would let two tests of one scene differ?
- **Clean up the duplicated test code**, now that `guidelines/testing.md` lets tests share helpers at their nearest common ancestor (the user, 2026-12-06): list the clones with a token-based detector (`npx jscpd src/tests`), then refactor group by group, each moved reference judged; the `pile` trio first (150 lines three times, one builder taking the shape and the iterations). A plan of its own, after the functions plan; not urgent.

## Speed of the tests app itself

- The harness, not the runtime, dominates a short group: samply on `--group atomic` (profiling build, RTX 2060) put 25% of the main thread in `Runtime::new_headless`, about 14% in decoding the PNG references (`fdeflate`, `png::filter::unfilter`) and about 13% in the SSIM comparison. Look at it in the profiling pass ([[Benchmarking]]):
	- Decode the references on Cpu tasks while the GPU renders, instead of inline?
	- An exact byte comparison before SSIM, which a passing test almost always satisfies?
	- Is device creation a fixed cost we can't avoid, or does something in `new_headless` (adapter enumeration, the memory budget query) take longer than it should?
