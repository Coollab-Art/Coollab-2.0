## Followups from [177-Command and Edit](../../post-mortems/177-Command%20and%20Edit.md)

- Load failures go through the editor's error sink (`errors/mod.rs`, `204-Error Reporting.md`) once projects exist: a missing ISF file is a status on its node, a corrupt save a one-off report with a fix.

## Plan from [207-Project Document and Sync](../../post-mortems/207-Project%20Document%20and%20Sync.md)

- Measure what Loro adds to the Player's browser bundle (the prototype only checked that it builds for wasm, `207-Project Document and Sync.md`).
- Projecting from Loro's change events (phase 6): every edit re-reads the whole document today, so a paste or an import of N nodes reads it once per node, pin value and wire (`TODO(Serialization)` in `document/projection.rs`). Following Loro's events would make edits, undo and a peer's changes one path, which the per-edit checks in `Edit::apply` then read. Measure a big paste into a big project first.
- 7, LAN live editing ([[Multi-User collaboration]]): deferred until using Coollab on a shared project shows the need for it. Open when it comes back: discovery (mDNS, with a manual address for networks that block it), authenticating and encrypting with the project id, whether it must work without a shared folder, and whether peers' drags and slider moves travel live.
- Try phase 6 with two real sessions on Google Drive: the tests stand in for the teammate with a second document writing into the folder. Other sync clients - Dropbox, OneDrive, Google Drive through rclone on Linux - were not measured: the probe that measured Google Drive is in git history (`project/sync_probe.rs`, removed after commit `3d1da538`).
- History trimming, deferred until a project's history grows (a day of heavy editing is 47 KiB consolidated, `207-Project Document and Sync.md`): acks that survive a person quitting, stored in the document; a minimum window of history kept; and a status naming whom trimming waits for ("Bob last opened it 3 days ago").
- The format-upgrade epoch, with the first format bump (`TODO(Multi-User)` on `DOCUMENT_FORMAT`): every session read-only while one migrates the snapshot and starts a fresh log.
- Persisted undo across restarts, kept as an idea: a journal of operation-id spans plus navigation data, reversed with Loro's own logic (a public API if there is one, else an upstream PR, a fork only as a last resort). Never by reusing the peer id, which corrupts a copied project.
- Recover a late peer's work after a format upgrade instead of dropping it: diff their old-epoch state against the epoch base, migrate the diff, re-apply it?
