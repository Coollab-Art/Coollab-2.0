## Followups from [177-Command and Edit](../../post-mortems/177-Command%20and%20Edit.md)

- Load failures go through the editor's error sink (`errors/mod.rs`, `204-Error Reporting.md`) once projects exist: a missing ISF file is a status on its node, a corrupt save a one-off report with a fix.

## Plan from [207-Project Document and Sync](../../post-mortems/207-Project%20Document%20and%20Sync.md)

- Measure what Loro adds to the Player's browser bundle (the prototype only checked that it builds for wasm, `207-Project Document and Sync.md`).
- 7, LAN live editing ([[Multi-User collaboration]]): deferred until using Coollab on a shared project shows the need for it. Open when it comes back: discovery (mDNS, with a manual address for networks that block it), authenticating and encrypting with the project id, whether it must work without a shared folder, and whether peers' drags and slider moves travel live.
- Try phase 6 with two real sessions on Google Drive: the tests stand in for the teammate with a second document writing into the folder. Other sync clients - Dropbox, OneDrive, Google Drive through rclone on Linux - were not measured: the probe that measured Google Drive is in git history (`project/sync_probe.rs`, removed after commit `3d1da538`).
- An epoch rewriting the document into a fresh one, only if the old shapes its readers keep accepting pile up (`342-Saved File Compatibility.md`): every session read-only while one migrates the snapshot and starts a fresh log.
- History trimming, deferred until a project's history grows (a day of heavy editing is 47 KiB consolidated, `207-Project Document and Sync.md`): acks that survive a person quitting, stored in the document; a minimum window of history kept; and a status naming whom trimming waits for ("Bob last opened it 3 days ago").
- Persisted undo across restarts, kept as an idea: a journal of operation-id spans plus navigation data, reversed with Loro's own logic (a public API if there is one, else an upstream PR, a fork only as a last resort). Never by reusing the peer id, which corrupts a copied project.
- What reaches across the document still projects it whole (`242-Projection from Change Events.md`): a scene added, removed or changed in its own fields, an asset. An import of many separate image files is quadratic. Derive the callable scenes, the signatures of the nodes placing them and their wires' visibility by dependency, from the touched assets and file scenes, once it shows.

## `DOCUMENT_FORMAT` bumped by hand collides

- Two sessions working in parallel both bumped `DOCUMENT_FORMAT` (`project/folder.rs`) to 5 - one for times in seconds (ebb8e3097), one for function parameters as types (07bf3e2d4). Merging the second's patch silently swapped them, caught only by reading the diff. A number bumped by hand in a shared tree collides. Maybe the format is the length of a list naming each bump's reason, so two bumps conflict as two lines in git; or a check that the format's history only grows?
