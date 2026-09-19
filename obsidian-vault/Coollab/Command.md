Sets up undo/redo and gives external drivers (UI, [[Plugin]]s, [[HTTP]], [[OSC]], agents — see [[AI Agent Integration]]) a uniform way to issue editor-level changes.

## Scope

- Commands are an **editor concern only**. The [[Coollab Player]] / runtime-only mode has no undo stack — would waste perf for no reason.
- `runtime` exposes plain mutating operations (set [[Blackboard]] value, register [[Variable]], etc.). It does NOT define Command objects with `do/undo`.
- `editor` defines Commands that wrap runtime ops + editor-only ops, and owns the undo stack.

## Two kinds of operations

- Editor-level (add node, remove node, connect, move, project structure changes) — only sources are UI, file load, agent. Always go through Commands -> undo stack.
- Runtime-level (parameter value, [[Variable]] change, [[Blackboard]] mutation) — sources include UI, [[OSC]], [[MIDI]], agent. From the UI / agent / [[Plugin]] they go through Commands (so undo works); from OSC / live perform they hit runtime ops directly with no Command wrapper (I think, but maybe it's only true in the [[Coollab Player]] and when we are in the editor, even if live performing, we can save to undo stack.

## Granularity / coalescing

- Default: consecutive commands modifying the same target merge into one undo entry (e.g., dragging a slider creates many value changes, but the stack stores one).
- Explicit "edit-done" signal breaks the merge group — fires on slider release, focus loss, color picker close, keyboard idle, etc.
- Some commands never merge: graph-structural changes (AddNode, Connect, etc.).

## Ephemeral updates

- Continuous OSC streams in [[Perform Mode]] bypass the undo stack entirely — they hit runtime ops directly.
- Reasoning: 30-min performance shouldn't reduce to one giant CTRL+Z entry; it shouldn't be on the stack at all (though we could automatically consider that edit-done after a delay, this would make undo work naturally. I think the only real concern is saving some performance (though it's minor))

## Transports

Once the command system exists, every external driver becomes a thin adapter that issues commands or runtime ops:

- [[OSC]] — live performance, [[MIDI]] bridges, [[TouchDesigner]] / [[Resolume]] / lighting console interop. Push model, low-latency, small messages, no schema. Already referenced in [[Variable]] as a "Custom" variable source.
- [[HTTP]] — agents, dashboards, CI, automation scripts. Request/response, schema-rich. See [[AI Agent Integration]].
- Both, eventually. They're not competing — they're two encodings over the same operations. Adding a transport later is cheap if the command set is well-shaped.

## Constraints from OSC

- Small message size, no schema => command/operation set needs flat, addressable, name-based form (e.g., `/var/myslider 0.5`).
- HTTP/JSON has no such constraint. Designing for OSC keeps the surface disciplined.

## How this changes the agent integration calculus

Once commands + a transport (OSC for perf, eventually HTTP for tooling) exist for non-agent reasons, agent control is near-zero additional work. This *strengthens* the "defer [[MCP]]" decision in [[AI Agent Integration]] — by the time agents need a bridge, the substrate will already be there.

## Open questions

- Where exactly does the Command trait live? `editor` itself, or a small crate? Probably `editor` since runtime doesn't need it.
- Coalescing key: same target + same command type, or also a time window?
- Do [[Plugin]]s get to register new Commands (e.g., a [[Generative AI]] plugin adding a "Generate from prompt" command), or are they limited to runtime ops? Cross-cuts with [[Plugin]].
## The seam in the node canvas

- [[egui-noodle]] never mutates the graph: `Canvas::show` returns `CanvasEvent`s (`NodesMoved` once per drag, `DeleteRequested` with the wires that bridge the removed nodes' chains, `ConnectRequested`, `NodeDroppedOnWire`, ...) and `node_graph/mod.rs` currently applies them with `Graph::apply`. The command layer replaces that one call site: each event becomes a command. Every `Graph` mutation already returns its inverse's inputs (`RemovedNode`, `Connected::New { displaced }`, `Inserted`), and `add_node_with_id` restores a node under its old id, so undo of a delete keeps every other id valid.
- Coalescing is already done for the canvas's own gestures: a drag is one event, a slide-apart is one event. Value edits inside node bodies still need the "edit-done" signal above.
