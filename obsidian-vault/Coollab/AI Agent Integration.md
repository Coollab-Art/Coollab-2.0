([[MCP]])
Notes on how external agents (Claude Desktop, etc.) will eventually interact with Coollab. The server side is built - `178-Editor HTTP and MCP.md` (which supersedes `69-MCP - HTTP - AI Agent Integration.md`).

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
	- Either extend `tests` with a `TestInput::SerializedGraph` (or project-file) variant alongside ISF + IrGraph
	- Or add `apps/coollab-cli` with `compile` (dump `OpSequenceDesc` JSON) and `render` (project -> PNG with optional variable overrides)

## What needs to be stable before the end-user-agent path is unblocked

- v2 project file format (load, save, modify by writing files)
- Node addressing — how the agent references a specific node in a project
- Parameter identity — how the agent references a specific input on a node
- Variable identity — currently being reworked, see [[Variable]]
- Node catalog discovery — what nodes exist, what their inputs are (including ISF inputs)
- Headless project CLI (above)

Most of these are also useful regardless of agents.

## Observations

- An agent doing batch work on Coollab files is just file IO plus a CLI invocation. An agent collaborating live with a user mid-edit is fundamentally different — needs a bridge into the running editor. Don't conflate them.
- Claude Code (the dev-debug consumer) already has bash, filesystem, and grep. The value of MCP is being consumed by clients that don't already have those tools (Claude Desktop, Cursor, etc.). Building MCP for a consumer that doesn't need it is wrapping for nothing.
- Headless tooling for full v2 projects is useful regardless of agents — CI, reproducibility, batch render. When agent integration arrives, it will lean on that tooling.
- The live-state bridge now exists: a local HTTP + SSE + MCP server in the editor and the `coollab-mcp` shim - `178-Editor HTTP and MCP.md`, and `guidelines/editor.md` "Driving the editor without clicking". What remains of this note is the file-based / headless-CLI side, which is unchanged.

- A route that screenshots the **whole editor window**, not just the preview. `view.screenshot` re-encodes the last frame the graph rendered, so an agent can verify *rendering* but nothing about the UI it just built - a node's body, a menu, a card row, a button. Without it the only fallback is a desktop GDI capture, which grabs whichever window happens to be in front (it caught an unrelated app mid-session) and is not the agent's to look at. Either a second command or a `scope: "preview" | "window"` argument on the existing one. Wants egui's own framebuffer rather than an OS capture, so it works headless and never sees anything outside Coollab.
- A route that renders at a **given size**, so a screenshot does not depend on how big the window happens to be. Lower value than the one above - the preview already follows the tab - but it makes an agent's captures reproducible, and would let one ask for a small thumbnail instead of a full-resolution readback.
