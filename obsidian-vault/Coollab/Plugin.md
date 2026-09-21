External code that extends Coollab — adds new node types, effects, output destinations, or integrations — without modifying core.

## What plugins are NOT

- They are not a replacement for an [[HTTP]] / [[MCP]] / [[OSC]] API. Plugins extend Coollab's *internal* capabilities (new nodes, new effects, new UI). Servers expose Coollab's *operations* to external clients. Different concerns.

## What plugins COULD host

Once the plugin system exists, integrations can ride on it instead of being baked into core:

- [[MCP]] server (see [[AI Agent Integration]]) — a plugin a user opts into for agent integration
- [[OSC]] server (see [[Command]]) — a plugin for live-performance setups
- [[HTTP]] API — same idea, plugin for tooling / dashboards / agents
- [[NDI]] output, [[Spout Syphon]], custom export formats — also plugin candidates

This keeps the core thin and lets users install only what they need. Cross-link with [[Marketplace]].

## Existing plugin-like things

- [[ISF]] shaders are already a kind of plugin (user-written nodes via ISF format)
- [[Python]] and [[Lua]] nodes (see Post-Mortem 67) are plugin-like — user-written code on the CPU side ([[CPU Nodes]])
- "Real" plugins would be Rust dylibs or [[WASM]] modules with broader access (custom rendering paths, editor UI extensions, hooks into runtime lifecycle)

## Open questions

- Distribution: marketplace ([[Marketplace]]) vs file-drop install vs both?
- Sandboxing: how to safely run Rust dylibs from third parties? [[WASM]] might be easier but less powerful.
- Do plugins get to register new Commands (see [[Command]])?
- API surface: which [[Runtime]] / editor internals do plugins need access to? Tied to the [[Variable]] system rethink and dual-app split.
- Do we need both plugins and [[HTTP]] API, or could plugins absorb that role entirely? Probably both — plugins serve in-process extension, HTTP/OSC serve out-of-process clients. But HTTP/OSC could be *implemented as plugins*.
- Since `177-Command and Edit.md`, `Command` is a trait and the registry (`command/registry.rs`) is a hand list - so a plugin-provided command is a registration hook away; the palette, `commands.list` and MCP tools would pick it up with no other change. Still to decide whether plugins get that hook, and whether their commands may produce `Edit`s (the `Edit` enum is deliberately closed).
