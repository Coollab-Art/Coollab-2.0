# Batch Steps and Outputs

*2026 September 30*

*Status: implemented.*

`history.batch` (first `edit.batch`) groups commands into one undo entry and rolls them all back if one fails (`177-Command and Edit.md`). It used to accept any command and answer with its last step's output only. That dropped every earlier output, so a script adding several nodes learned one id. And some steps were silently wrong inside a batch: a window capture showed the editor from before the batch. Now it answers one output per step, and takes only commands that mutate the document.

## Alternatives considered

**One output per step, vs. the last step's output.** The user's case: *"Imagine i want to add many nodes, and get back the ids of all of them."* The batch answers `CommandOutput::Batch`, an array as long as its step list, with `null` for a step that returns nothing. A top-level command that returns nothing is `null` too, rather than the `{}` it used to be, so the two read the same.

**A nested batch nests, vs. being flattened or turned into text.** Over HTTP a batch inside a batch is an array inside the array. MCP content blocks are a flat list, and the first proposal was to fall back to a JSON text block for an inner batch. The user asked why an array could not contain an array, and it can: MCP's `structuredContent` takes arbitrary JSON, so a batch's result carries `structuredContent: { outputs }` with the exact nesting, plus the same JSON as a text block for clients that read only the blocks, as the MCP specification asks. Flattening every step's blocks into one list would have lost which output belongs to which step as soon as batches nest.

**Classifying every command, vs. refusing only the window capture.** The first fix refused just the window capture, the one step that showed a visibly wrong picture. Looking at the other non-edit commands turned up more:
- **Frame queries** (both screenshots, the preview's last error) read what the frame computed before any command ran: the render, the UI's layout, the last error. Inside a batch they describe the editor as it was before it. Sent as their own request after the batch, they are correct.
- **History commands** (undo, redo, ending an entry) are a real bug. The batch's undo entry is open while its steps run. An undo step pops the *previous* entry and applies it outside that open entry. The batch's own undo then doesn't revert it, committing the batch clears the redo stack so it can never be redone, a later failing step's rollback doesn't reverse it, and if it conflicts with an earlier step it can fail half-applied.
- **UI commands** (palette, nodes menu) aren't undone when a batch rolls back. Minor, but not what "all or nothing" promises.
- **Document queries** (`document.dump`, `commands_registry.list`) are harmless: they read the document as the earlier steps left it, and a failing batch returns no outputs.

~~So every command declares what it mutates - `Mutates::Document | Nothing | EditorState` - as `StaticMutates::MUTATES`, a constant the registry reads without building the command, and a batch takes only `Document`.~~ Now `Risk::Undoable`, declared as `StaticRisk::RISK` (`190-Command Risk.md`). It checks every step before running any, so a refused step has nothing to roll back, and the error says to send that step as its own request. `canvas.select` mutates the `Document` only because the selection currently decides which node the preview renders; once the rendered node is chosen properly it mutates `EditorState`.

**Document edits only, vs. edits plus document queries.** Document queries were allowed at first, as harmless, with the queries split into document and frame queries to tell the harmless reads from the stale ones. The user asked for a use case and there was none worth the rule: every step is fixed before the batch runs, so nothing inside it can act on a query's answer; the edits already return the ids they mint; and the document is current the moment the batch returns, so a `document.dump` sent next answers the same, one frame later. The only thing a query inside a batch buys is that nothing can land between the edits and the read, which no client needs today. With queries out, the two query classes had no reader left to tell them apart, and merged.

**Is the classification worth having at all.** The user doubted it, and on the batch alone it would not be: the batch asks one question, "does this only mutate the document". What makes it pay is MCP's tool annotations: a client runs a tool marked `readOnlyHint` without asking the user first, and `Mutates::Nothing` is exactly that, so `tools/list` reports it and an agent can take a screenshot or dump the document without a prompt each time. `commands_registry.list` reports it too. The undo history and UI state (open menus, the palette) were two values at first, `UndoHistory` and `Ui` (itself first `View`, which collided with the `view.*` id group of the time). Nothing but the batch's refusal message told them apart, and one message covers both, so the user merged them into `EditorState`: everything but the document, which undo never reverts.

**`Mutates`, vs. "kind", "type", "effect", "category" or "archetype".** The classification was first `CommandKind`, declared through a trait named `CommandType`, so one concept went by two words. The user asked for one term:
- "Kind" says nothing about *what* is classified, and "type" collides with Rust's own - "command type" already means the struct.
- "Category" is as vague, and the nodes library already uses it for its menu sections. "Archetype" (the user's suggestion) means a model others are copied from, or in ECS a set of component types - it reads like a template.
- "Effect" was adopted briefly: it names the question, but in Coollab an effect is first a visual effect, and "the effect of a query" means "none".
- ~~`Mutates` names the question and lets each value name its answer - `Mutates::Document`, `Mutates::Nothing` - so the values explain themselves, the batch rule reads as its own justification, and the name `Edit` is no longer shared between the `Edit` type and an enum value. It is also the distinction MCP itself draws (read-only or not).~~ Renamed `Risk` once the values answered a different question, what a call can cost the user (`190-Command Risk.md`).

The cost is the "this command is a query" vocabulary, which the user was sorry to lose. It survives as prose: a command that mutates `Nothing` is a query, and the guidelines and the `Nothing` variant say so.

The batch's id moved from `edit.batch` to `history.batch` with the regrouping of every command id, in `184-Command Ids and Groups.md`.
