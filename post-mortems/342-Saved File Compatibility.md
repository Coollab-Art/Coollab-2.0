# Saved File Compatibility

*2026 December 9*

Four students started a project with 2.0.0-alpha.2, shared on Google Drive, so from that release on what Coollab saves must keep opening. The `persistence` files (settings, scene packages, the clipboard) already migrated through versioned chains; the project document, a Loro CRDT, had only `DOCUMENT_FORMAT` and its refusal of a newer one, the migration being planned as an upgrade epoch (`207-Project Document and Sync.md`).

## Alternatives considered

**An old shape upgraded as it is read, vs migrated on open with an upgrade epoch.** 207 planned the epoch: at a format bump, every session read-only, one peer migrates the state as JSON into a fresh document and starts a new log. It keeps the readers free of old shapes, but drops the undo history at each bump, needs a freeze protocol built and tested over Google Drive, and loses a late peer's offline work. Chosen with the user: each stored type reads its old shapes too (`serde(default)`, `serde(alias)`, a `Deserialize` taking both), so old history and peers on older builds keep working with no rewrite. The cost accepted: reading an old shape stays in the code for good, since the history is never rewritten. The epoch stays possible later to clear old shapes out, if they pile up.

**A project's format raised when a newer build opens it, vs locking only the projects it created.** Reading old shapes needs no change to the project, but what a newer build writes may be misread by an older one - an unknown variant fails a UiNode's parse. So a change an older build would misread or refuse, a new variant included, bumps `DOCUMENT_FORMAT`, and opening a project of an older format records the newer one in its manifest: the older builds then refuse it rather than misread it. Raised at open rather than at the first change, since opening already writes (the consolidation snapshot); the cost is that opening a shared project with a newer build makes everyone update. The first bump, to 2, is `WireReading::NumberToDuration`, added after alpha.2.

**Old projects load, but may look different, vs keeping how they look.** `guidelines/GENERAL.md` had said that once projects exist, every change moving a reference image is asked first. The user chose that during the alpha a project must open but may render differently: references keep being regenerated and reported, and a change altering how existing projects look says so in the changelog.
