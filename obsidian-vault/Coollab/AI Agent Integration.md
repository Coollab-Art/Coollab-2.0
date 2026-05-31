([[MCP]])
Notes on how external agents (Claude Desktop, etc.) will eventually interact with Coollab. The decision to defer all server infrastructure for now is recorded in `post-mortems/69-MCP - HTTP - AI Agent Integration.md`.

## File-based vs live-state per task

Walked through every agent / dev-debug task. Almost none require a running editor:

- File-based (no editor needed):
	- Run snapshot tests => `cargo run -p tests`
	- Inspect compiler output for an ISF => tiny CLI on `isf::compile`
	- Inspect compiler output for a v2 project => headless project CLI, once project format exists
	- Render a project to PNG => headless project CLI / extend tests
	- Reproduce a user-reported bug => project file -> headless CLI -> PNG
	- Agent renders project at custom parameters => project file -> headless CLI, agent does file IO
- Live-state (running editor required):
	- Agent collaborates live with user mid-session — needs HTTP/MCP bridge
	- Live variable values mid-session for dev debugging — needs HTTP/MCP bridge, but no concrete need today

Pattern: file-based covers almost everything. Live-state matters only for the live-collab pattern, which is a future feature (adjacent to [[Multi-User collaboration]]).

## Headless project CLI

- The test runner now accepts non-ISF inputs (see [80-Runtime Graph Snapshot Tests](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md)); the remaining piece is feeding it full v2 project files once [[Serialization]] lands.
- Useful regardless of agents — CI, batch render, reproducibility, snapshot diffs for projects.
- Concrete shape when the time comes:
	- Either extend `apps/tests` with a `TestInput::SerializedGraph` (or project-file) variant alongside ISF + RuntimeGraph
	- Or add `apps/coollab-cli` with `compile` (dump `RuntimeGraphDesc` JSON) and `render` (project -> PNG with optional variable overrides)

## What needs to be stable before the end-user-agent path is unblocked

- v2 project file format (load, save, modify by writing files)
- Node addressing — how the agent references a specific node in a project
- Parameter identity — how the agent references a specific input on a node
- Variable identity — currently being reworked, see [[Variable]]
- Node catalog discovery — what nodes exist, what their inputs are (including ISF inputs)
- Headless project CLI (above)

Most of these are also useful regardless of agents.

## Open questions

- Will the live-collab pattern (agent and user editing the same project together in-session) actually become a real feature, or will batch/file-based always suffice? Drives the eventual decision to build MCP or not.
- If/when MCP becomes the right call, transport: stdio (Claude Desktop spawns Coollab as subprocess) or HTTP/SSE (attach to running editor)? Decide when there's a concrete consumer.

## Observations

- An agent doing batch work on Coollab files is just file IO plus a CLI invocation. An agent collaborating live with a user mid-edit is fundamentally different — needs a bridge into the running editor. Don't conflate them.
- Claude Code (the dev-debug consumer) already has bash, filesystem, and grep. The value of MCP is being consumed by clients that don't already have those tools (Claude Desktop, Cursor, etc.). Building MCP for a consumer that doesn't need it is wrapping for nothing.
- Headless tooling for full v2 projects is useful regardless of agents — CI, reproducibility, batch render. When agent integration arrives, it will lean on that tooling.
