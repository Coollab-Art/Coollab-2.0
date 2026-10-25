## Followups from [177-Command and Edit](../../post-mortems/177-Command%20and%20Edit.md)

- Load failures go through the editor's error sink (`errors/mod.rs`, `204-Error Reporting.md`) once projects exist: a missing ISF file is a status on its node, a corrupt save a one-off report with a fix.

## Plan from [207-Project Document and Sync](../../post-mortems/207-Project%20Document%20and%20Sync.md)

- 0a, prerequisites: switcher thumbnails into view state; a stable identity per definition (stable id plus content hash); authored pin values in the document ([[Variable]], `210-Authored and Live Values.md`).
- 0b, prototype our `Document` on [[Loro]] before building on it. To measure: the typed serde translation vs `lorosurgeon`; child containers created in `AddNode`, and undoing a node deletion; whether solo undo through `UndoManager` is exact; coalescing driving `group_start` / `group_end`; document size after a day of edits; per-record overhead; load time uncompacted vs consolidated; migrating a snapshot; detecting "you both changed this" (`get_last_editor` plus walking the history). Then confirm Loro.
- 1, persistence core in a new generic package (record framing, atomic writes with retries, envelope, migration chain, platform storage trait, fixtures) plus the settings system ([[User Settings]]).
- 2, the project as a CRDT document: New / Open / recent, untitled project in user data, one record per commit, heartbeat, consolidation for a single live session, views projected from document events, the drag preview layer, undo through `UndoManager` ([[Editor]], `209-Undo Scope and Drag Preview.md`).
- 3, scenes as nodes ([[Scene]], `211-Scenes and Library Copies.md`). 4, clipboard copy and paste. 5, assets ([[Embedded Assets Library]], `208-Project Assets.md`). 6, shared-folder sync, starting with a Drive spike that measures delay and partial syncs ([[Multi-User collaboration]]). 7, LAN live editing.
- Persisted undo across restarts, kept as an idea: a journal of operation-id spans plus navigation data, reversed with Loro's own logic (a public API if there is one, else an upstream PR, a fork only as a last resort). Never by reusing the peer id, which corrupts a copied project.
- Recover a late peer's work after a format upgrade instead of dropping it: diff their old-epoch state against the epoch base, migrate the diff, re-apply it?
- "Is everything on this computer?": a per-file check for files that live only in the cloud (Windows `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`, macOS dataless files), shown as a status and checked again when entering [[Perform Mode]], with a "download everything" action.
