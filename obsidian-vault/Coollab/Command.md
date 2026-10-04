Sets up undo/redo and gives external drivers (UI, [[Plugin]]s, [[HTTP]], [[OSC]], agents — see [[MCP]]) a uniform way to issue editor-level changes.

## Two kinds of operations

- Editor-level (add node, remove node, connect, move, project structure changes) — only sources are UI, file load, agent. Always go through Commands -> undo stack.
- Runtime-level (parameter value, [[Variable]] change, [[Blackboard]] mutation) — sources include UI, [[OSC]], [[MIDI]], agent. From the UI / agent / [[Plugin]] they go through Commands (so undo works); from OSC / live perform they hit runtime ops directly with no Command wrapper (I think, but maybe it's only true in the [[Coollab Player]] and when we are in the editor, even if live performing, we can save to undo stack.

## Ephemeral updates

- Continuous OSC streams in [[Perform Mode]] bypass the undo stack entirely — they hit runtime ops directly.
- Reasoning: 30-min performance shouldn't reduce to one giant CTRL+Z entry; it shouldn't be on the stack at all (though we could automatically consider that edit-done after a delay, this would make undo work naturally. I think the only real concern is saving some performance (though it's minor))

## Transports

Once the command system exists, every external driver becomes a thin adapter that issues commands or runtime ops:

- [[OSC]] — live performance, [[MIDI]] bridges, [[TouchDesigner]] / [[Resolume]] / lighting console interop. Push model, low-latency, small messages, no schema. Already referenced in [[Variable]] as a "Custom" variable source.
- [[HTTP]] — agents, dashboards, CI, automation scripts. Request/response, schema-rich. See [[MCP]].
- Both, eventually. They're not competing — they're two encodings over the same operations. Adding a transport later is cheap if the command set is well-shaped.

## Constraints from OSC

- Small message size, no schema => command/operation set needs flat, addressable, name-based form (e.g., `/var/myslider 0.5`).
- HTTP/JSON has no such constraint. Designing for OSC keeps the surface disciplined.

## Still to build

The core is implemented - `177-Command and Edit.md` (Command trait, Edit, two-stack history, coalescing, palette, keymap) and `178-Editor HTTP and MCP.md` (HTTP + SSE + MCP server, session directory, `coollab-mcp` shim). Open items:

- Recording log: JSON-lines of every top-level command through `execute`, per-frame drags included, plus a replayer that POSTs each line and remaps recorded node ids onto the ones the responses return. Deferred until there are users to send recordings and the command set stops changing weekly.
- Jobs for long-running commands (image/video export, "generate a graph from a prompt"): the late answer itself is `CommandCompletion::Pending` and, over MCP, a task (`186-Editor Server on rmcp.md`). Still open: progress (as `GET /events` SSE events, and MCP progress notifications, which also keep a held-open call alive past a client's idle timeout), and a job id with `job.status` / `job.cancel` for `POST /command` callers, which today can only hold the request open or hang up. A mutating job issues an ordinary `Batch` on the UI thread when it completes, so asynchrony never reaches the history. This is where the [[Task]] system attaches.
- `clients/coollab.py`: a library that reads the session directory, picks an instance by the same rule as the shim, fetches `commands_registry.list` once and dispatches through `__getattr__` - nothing generated ahead of time, so it never goes stale. Optional `write_stubs()` dumping a `.pyi` from the live editor for autocomplete.
- A "Set up AI agent integration" menu item that copies the `claude mcp add coollab -- <path to coollab-mcp>` line, or writes the config for known clients, so nobody hand-edits JSON. See [[MCP]].
- Status-bar indicator whenever an HTTP/MCP client is attached, and the bound port - external control must be visible, since there is no enabling flag.
- Palette: commands whose arguments a small inline form could collect become visible too (today: visible iff no arguments). Show `Availability::Unavailable { fix }` as a one-click button.
- Keymap: which of redo's chords a button shows first should be per-platform (Ctrl+Y on Windows, Cmd+Shift+Z on macOS); a `KeySpec::Physical` binding must be displayed through the current layout (physical `W` reads "Z" on AZERTY) and needs a defined fallback where `physical_key` is absent (web).
- Scoped keymaps, VS Code-style "when" contexts: a binding that applies only while a given window or dialog has focus. Today a dialog reads Enter itself (the palette, the Debug menu, the image export dialog), deliberately outside the keymap (`191-Command Buttons and Key Bindings.md`). Worth it once several windows want the same key, or users want to rebind a dialog's keys. Nothing needs it yet.
- `CommandContext` grows by one field, one positional `new()` parameter and two threading lines at its construction sites in `app_state` for every menu or dialog a command can open (`palette`, `nodes_menu_request`, `image_export_dialog`). Group the editor's view state into one struct passed as a single `&mut`? Ties into splitting `AppState` in [[Editor]].
- Pan and zoom are camera state inside `Canvas::show`, never commanded. A script sets a final view with a `canvas.set_camera` command rather than replaying wheel deltas; a collaborator's viewport would be presence data on its own channel, not the command stream.
- Stateful grouping for open-ended clients (`history.begin_group` / `end_group`, or a transaction id) was rejected until something needs it: a client that crashes mid-group leaves the user's undo broken, so it needs session-scoped auto-commit first.
- `preview_root` is derived view state (`preview_override.or(last_single_selection)`) as a placeholder; the graph's real output will be document data with its own `Edit`. See [[Layer]].
- File access from commands goes through the editor's `files.rs`, native only, with `unsupported_in_browser!` in a browser. The platform storage layer (files on native, a download / browser storage on the web, like eframe's `Storage`) comes with the web Editor itself (`188-Web Editor.md`); move the [[Debug Option]] persistence onto it then, so it works in a browser too.
