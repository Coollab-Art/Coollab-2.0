Store screenshots and ensure shaders still compile and render the same as on the screenshot

## Follow-ups from [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md)

- `TestInput::UiGraph(PathBuf)` variant — once the [[IrGraph UI]] compiler lands, the test runner needs a third input source that compiles a `.ui-graph` file and feeds its `IrGraph` to the same per-test-case pipeline. Same `TestCase` JSON5 sidecar mechanism applies.
- `TestInput::SerializedGraph(PathBuf)` variant — for testing precompiled `OpSequenceDesc` blobs once [[Serialization]] / [[Marketplace]] land. The test runner's `Test` enum already accommodates a third variant; no further refactor needed.
- Mock fixtures for non-deterministic IO test sources, each designed when the corresponding test lands:
	- [[Video Player]] — committed test `.mp4` + ffmpeg deterministic frame seeking
	- [[Audio Input]] — synthetic buffer injection instead of real device (cpal stream stub?)
	- [[NDI]] — mock receiver providing a known frame
	- [[MIDI]] — queue injection

- Tests in a run share one wgpu device, so one test's GPU error can be reported as another test's failure — see [[Test Isolation]]