Running a project with no window at all: CI, batch rendering, offline rendering to a video file, reproducing a user's bug from their project file. It runs on project files, so it waits on [[Serialization]]. Video export itself is an output config, see [[Global Architecture]].

- What it would serve, none of which needs a running editor:
	- Inspect compiler output for a v2 project
	- Render a project to PNG, or to a video file
	- Reproduce a user-reported bug => project file -> headless CLI -> PNG
	- Render a project at custom parameters (an agent does the file IO)
- The test runner already accepts non-ISF inputs (see [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md)); the remaining piece is feeding it full v2 project files.
- Concrete shape when the time comes:
	- Either extend `tests` with a `TestInput::SerializedGraph` (or project-file) variant alongside ISF + IrGraph
	- Or add `apps/coollab-cli` with `compile` (dump the `RtFunctionDesc` as JSON) and `render` (project -> PNG with optional variable overrides)
- The editor's `--hidden` is not this: it only makes the window invisible, so it still needs a desktop session and runs the whole editor. A headless mode needs no window, like `Runtime::new_headless`.
