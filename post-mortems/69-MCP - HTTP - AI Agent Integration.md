# AI Agent Integration

*2026 May 8*

*Superseded by [178-Editor HTTP and MCP.md](178-Editor%20HTTP%20and%20MCP.md) - the live-state use case this file was waiting for arrived (an agent driving the running editor through the command system of `177-Command and Edit.md`), so the editor now serves HTTP and MCP. The file-based default below still describes the reasoning at the time.*

## Decision

**Defer all MCP and HTTP server work. Default agent integration to file-based.**

When agent integration eventually happens, agents will read/write project files and invoke a headless CLI (compile or render), reading back PNGs and JSON. A live-editor bridge (HTTP, MCP, or otherwise) will be added only when a concrete use case genuinely requires live-editor-state - most likely *"user edits in the editor while an agent suggests or modifies in the same session,"* which is a future feature.

The two use cases on the table collapsed differently:
- **End-user agent** (external Claude builds/modifies projects on the user's behalf) - handled file-based by default
- **Dev/debug introspection** (agents inspect runtime state during Coollab development) - no infrastructure needed; existing tools (snapshot tests, `cargo xtask`, bash, grep) already cover it

## Alternatives considered and rejected

**A. Build a small read-only MCP server on the running editor now.** Pitch: get value out of MCP for dev/debug today, learn the protocol, prepare the end-user-agent path. Rejected because every interesting introspection tool (snapshot tests, compiler output for a file, render to PNG) is already file-based or trivially so. The remaining live-state surface (variable values, in-memory unsaved project) had no concrete dev/debug use case we could name.

**B. Dev-only HTTP API on the running editor (Cargo feature, off in release), with MCP later as a thin adapter.** Same rejection reason as A - dev tasks don't actually need a running editor. Plus: MCP's value-add over plain HTTP is auto-surfacing tools to LLM clients like Claude Desktop. For Claude Code (the dev-debug consumer), bash + curl already covers that - MCP buys nothing. And a localhost HTTP server on a long-running GUI app is heavy artillery for problems headless CLIs solve better.

**C. Build the end-user-agent MCP now to inform API design.** Pitch: dogfood the agent surface while the project format and node catalog are being shaped, so they're designed with agent consumption in mind. Rejected because those internals are still in flux (variable system rethink, dual-app split, future Lua/Python nodes), and an MCP built against a moving target is constant rewrites for no shipped value. The forcing function - "designed with agent consumption in mind" - is achievable from notes alone, no working implementation required.

The position is not "MCP is wrong." It is: MCP and HTTP servers are the right reach when a live-state use case justifies them. Dev/debug introspection is not such a use case, and neither are file-based agent operations.

~~Forward-looking notes (research, open questions, what needs to stabilize before the end-user-agent path is unblocked) are in `Obsidian-Vault/Coollab/AI Agent Integration.md`.~~ That note is gone: the bridge it planned shipped (`178-Editor HTTP and MCP.md`), the headless side moved to `Headless.md`, the identity questions live in `Node Identity.md`, `Variable.md` and `Serialization.md`, and what agents still lack is in `MCP.md`, all in `obsidian-vault/Coollab/`.
