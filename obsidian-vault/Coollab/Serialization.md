## Followups from [177-Command and Edit](../../post-mortems/177-Command%20and%20Edit.md)

- Load failures go through the editor's error sink (`errors/mod.rs`, `204-Error Reporting.md`) once projects exist: a missing ISF file is a status on its node, a corrupt save a one-off report with a fix.

## Plan from [207-Project Document and Sync](../../post-mortems/207-Project%20Document%20and%20Sync.md)

- Measure what Loro adds to the Player's browser bundle (the prototype only checked that it builds for wasm, `207-Project Document and Sync.md`).
- Projecting from Loro's change events (phase 6): every edit re-reads the whole document today, so a paste or an import of N nodes reads it once per node, pin value and wire (`TODO(Serialization)` in `document/projection.rs`). Following Loro's events would make edits, undo and a peer's changes one path, which the per-edit checks in `Edit::apply` then read. Measure a big paste into a big project first.
- Reading a peer's segment (phase 6): a torn last record there is most often Drive having uploaded half of it, not a crash - read silently up to it and read again on the next folder change, where our own torn record warns the user (`project/folder.rs`).
- Untitled projects pile up in the machine folder's `projects/`: nothing removes one that was left without being saved as. A cleanup, or reuse of an empty one?
- Edits made in the moment before the startup project has opened are dropped when it replaces the empty document. Block commands until then, or open on the UI thread?
- "Save as" from an untitled project removes its folder while a save already started may still append to it, recreating a stray `untitled-*` folder.
- 5, assets ([[Embedded Assets Library]], `208-Project Assets.md`). 6, shared-folder sync, starting with a Drive spike that measures delay and partial syncs ([[Multi-User collaboration]]). 7, LAN live editing.
- Persisted undo across restarts, kept as an idea: a journal of operation-id spans plus navigation data, reversed with Loro's own logic (a public API if there is one, else an upstream PR, a fork only as a last resort). Never by reusing the peer id, which corrupts a copied project.
- Recover a late peer's work after a format upgrade instead of dropping it: diff their old-epoch state against the epoch base, migrate the diff, re-apply it?
- "Is everything on this computer?": a per-file check for files that live only in the cloud (Windows `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`, macOS dataless files), shown as a status and checked again when entering [[Perform Mode]], with a "download everything" action.
