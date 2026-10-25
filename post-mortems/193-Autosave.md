# Autosave

*2026 October 5*

*Status: decided, not yet implemented. Waits for project serialization; the trigger it runs on exists (`tasks::Trigger`, `192-Task System.md`).*

Autosave is the first change-driven task: how often it runs, and what it writes, were settled while designing the task system's coalescing trigger.

## Alternatives considered

**The project itself, vs. a recovery file.** A recovery copy beside the project (Blender, Photoshop, Office), with the project changing only on an explicit Save, was the recommended default. The user chose the Figma / VS Code `afterDelay` model: the project is always saved and there is no Save step. Consequences accepted with it: ~~writes are atomic (a temporary file renamed over the project, since there is no other copy to fall back to; `files::write_file` already does this),~~ a failed save is loud (a persistent error in the UI, since nothing else tells the user), a never-saved project needs a place in user data until it is named~~, and version control and sync clients see at most one write every five seconds~~. The project became a CRDT written as append-only segments, one record per commit (`207-Project Document and Sync.md`).

~~**The undo history is serialized alongside the document, capped.** With the project overwritten on every save, undo across sessions is the safety net, so the history is saved too, rather than lost when the editor closes (a rotating set of snapshots, JetBrains-style, was the alternative). It is capped at about 1000 entries, so rewriting it in full on every save stays bounded and no append-only journal is needed. A count doesn't bound the *size* when an entry carries a large payload; measure the save time with a full history once `Document` is serializable.~~ Undo lasts a session; the document's history timeline is the safety net across restarts (`209-Undo Scope and Drag Preview.md`).

~~**Intervals: `settle` 0, `min_interval` 5 s, `max_delay` 30 s.** My first values had a one-second settle, so the save ran once the user paused. The user pointed out that someone who edits continuously would then be saved only at the 30 s deadline, and that five seconds is the *ideal gap*, not a minimum quiet time. So: no settle, a save every five seconds while there are unsaved changes, and the 30 s deadline only matters when more important work keeps the task waiting. The first edit after a quiet period saves immediately, which is harmless since every document state is valid. Dragging a slider arms the trigger every frame and saves every five seconds during the drag, so the document clone taken on the UI thread must stay cheap. Thirty rather than sixty seconds for the deadline is a judgment call.~~ These intervals timed rewriting whole files. Appending makes a write tiny, so every commit is written at once and flushed at most once a second (`207-Project Document and Sync.md`).

**Closing the app runs a final save, and asks if it fails.** The trigger is forced and its task is `OnQuit::Finish`, awaited before exit. If the save fails, closing offers Keep open (the default, so the user can free space or fix permissions), Retry, or Close anyway naming what will be lost. Asking rather than refusing: a user is never trapped in an app they can't close. An OS shutdown gives only a short grace period, so there the save is attempted once and never blocks.
