SQlite instead of json?
A human-readable (not binary) format is nice: https://tec.design/insights/the-great-inversion

## Followups from [64-Project Save-Load](../../post-mortems/64-Project%20Save-Load.md)

- **Scene removal**: `SCENE_PATHS` is updated on add but no removal UI yet. When implemented, must sync `SCENE_PATHS`.
- **Multiple project files / "Save As"**: Currently hardcoded to one file. Add file picker later.
- **Graph persistence**: The visual node graph (`Graph` struct) isn't saved because it has no content yet. Will need saving when the node editor is populated.
- **Version migration**: `ProjectData.version` is checked on load. Future schema changes can add migration logic keyed on version number.

## Followups from [177-Command and Edit](../../post-mortems/177-Command%20and%20Edit.md)

- `GraphNode::Switcher` holds an `egui::TextureHandle` (the card thumbnail), so a `Document` cannot be written at all until the thumbnail moves to a `NodeId`-keyed side table in view state. Same for `SwitcherCard`.
- `Edit`, `GraphNode`, `ClassicalNode` need serde derives, and the document a version field. `NodeId { site, counter }` and `Wire<NodeId>` already serialize (noodle's `serde` feature).
- Persist the undo history alongside the project, or persist the command / edit log and replay it? Persisting `Edit` makes it a versioned on-disk format needing migration on every change - a real tax on a type whose value is being internal and free to change. The log is what offline merging would need (see [[Multi-User collaboration]]). Neither is built.
- Load failures go through the editor's error sink (`errors/mod.rs`, `204-Error Reporting.md`) once projects exist: a missing ISF file is a status on its node, a corrupt save a one-off report with a fix.
