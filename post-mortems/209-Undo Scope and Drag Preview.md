# Undo Scope and Drag Preview

*2026 October 25*

*Status: decided, not yet implemented. Comes with the project document (`207-Project Document and Sync.md`), which replaces `History`'s two stacks with Loro's `UndoManager`.*

What Ctrl+Z covers once the project is a shared CRDT document with several scenes, and how a drag is recorded.

## Alternatives considered

**One undo history per person per project, vs. one per scene.** The user's first model: one history per scene, since Ctrl+Z in a scene's tab is expected to affect that scene and scenes were then going to be separate files. It forces a second history for edits that belong to no scene or to several (extracting a scene, changing a scene's interface, which rewires its instances elsewhere, outputs, mappings, asset imports) and a rule for which one Ctrl+Z hits, or edits duplicated into several stacks. Chosen: the Figma model - one history, Ctrl+Z undoes my latest change wherever it is and switches to its scene and frames its nodes. It behaves like per-scene undo while working in one scene. Undo only reverses my own changes, on top of everyone else's work; it never rewinds the shared document.

**Undo for the session only, vs. undo across restarts.** `193-Autosave.md` made the persisted history the safety net for always-saved projects, and the user wanted to keep it. Loro's `UndoManager` lives in memory and is bound to the session's peer id. Reusing the peer id across sessions was raised and rejected: the stack is empty after a restart anyway, and a copied project would write two histories under one id. Rejected for now: our own journal, inverting `diff`s ourselves, which is hardest for restoring deleted nodes and for text. The user chose to keep it simple: undo lasts a session, and after a restart the history timeline restores any earlier version. A journal of operation-id spans reversed by Loro's own logic stays an idea in the vault's `Serialization.md`.

**One undo step per command, grouped by coalescing, decoupled from persistence.** Each command that reaches the document is one Loro commit, written at once (`207`). Coalescing (keyboard nudges, a slider driven over MCP, the wheel) drives `UndoManager`'s `group_start` / `group_end`, closing lazily on the next command as `177-Command and Edit.md` designed; that is harmless now that saving no longer waits for the entry to close. A conflicting remote change can split a group, which is accepted.

**A drag committed once on release, behind a preview layer, vs. a `MoveNodes` every frame.** Today the editor turns each frame of `egui-noodle`'s `NodesMoved` into a `MoveNodes` command that writes the document, and coalesces them into one undo entry. In a CRDT every one of those writes stays in the history - sixty operations a second, which can't be squashed afterwards. Chosen: during a drag the in-progress positions live in an overlay the canvas draws and travel on Loro's live channel (`EphemeralStore`), so the user and peers see the node move every frame; one `MoveNodes` is committed on `MovePhase::Finished`. `egui-noodle` keeps reporting every frame (`200-Application Owns Identity.md`); what changes is that the editor no longer writes each frame into the document. Slider drags work the same way. A crash mid-drag returns the value before the drag, which the user judged fine.
