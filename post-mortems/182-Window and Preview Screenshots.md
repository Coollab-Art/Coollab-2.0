# Window and Preview Screenshots

*2026 September 24*

*Status: implemented.*

An agent driving the editor over HTTP/MCP could only see the preview: `view.screenshot` re-encoded the last frame the graph rendered, so nothing about the UI it had just built (a node's body, a menu, a card row) was visible, and the only fallback was a desktop GDI grab that took whichever window happened to be in front. It now has `window.screenshot`, which captures the editor's own UI, and `preview.screenshot`, which can render at a given size so a capture does not depend on the window's size.

## Alternatives considered

**Which frame a window capture shows: the one painted right after the command, not the previous one.** Keeping the previous frame's paint jobs and re-rendering them synchronously inside the command would be simplest, but that frame was laid out before the *previous request's* edits ran, so "add a node, then screenshot" would miss the node. Commands run after the current frame's widgets are built, and the HTTP listener waits for each answer before handing over the next request, so by the time a capture runs, every earlier request has been reflected in the current frame's layout. The capture is therefore taken when that frame is painted. It was first deferred one frame further, so that a capture batched after edits would show them. That case is gone because `history.batch` now refuses a capture (`183-Batch Steps and Outputs.md`), and the extra frame and second queue went with it.

**A deferred answer, vs. keeping every command synchronous.** The command layer assumed a command hands back its output immediately, and both protocols built their reply there and then. A frame is painted only after every command in it has run, so the answer has to wait. That took three pieces: a `CommandOutput::PendingWindowCapture` marker, `mcp::Reply::AfterWindowCapture { id }` with `mcp::tool_call_answer` to write the late reply, and `server::AwaitingWindowCapture`, which `AppState` keeps in `window_captures` and answers from `paint_egui`. A UI-issued capture has nobody waiting and is dropped.

**Re-rendering egui into an offscreen texture, vs. copying the surface.** Adding `COPY_SRC` to the surface and copying it before `present` looks cheaper, but a surface is not guaranteed to allow copies, and a minimized window has no surface texture at all. Drawing the same paint jobs a second time into a texture from the runtime's pool, in the surface's format (egui's pipeline is built for it), and reading it back with `ImageData::from_gpu` + `to_cpu_image_rgba8` works in both cases and reuses the runtime's readback. It also never sees anything outside Coollab, which a GDI grab does.

**Two commands, vs. one `view.screenshot` with a `scope: preview | window` argument.** The note that asked for this left both open. A requested `size` only means something for the preview: egui cannot lay the real UI out at a second size without running the UI a second time in the frame, which changes its memory and animations and makes widgets issue their commands again. One command with `scope` would therefore take an argument that is invalid for half its values, so each capture got its own command with its own description in `commands_registry.list` and the MCP tool list.

**The sized preview renders synchronously, vs. rendering the next frame at that size.** Both perturb stateful operations like frame history and feedback by one frame. The deferred version also shows a wrongly sized image in the Preview tab for that frame and would need the same deferral machinery, so the command renders one extra frame on the spot, without stepping time.
