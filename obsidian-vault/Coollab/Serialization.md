SQlite instead of json?
A human-readable (not binary) format is nice: https://tec.design/insights/the-great-inversion

## Followups from [64-Project Save-Load](../../post-mortems/64-Project%20Save-Load.md)

- **Scene removal**: `SCENE_PATHS` is updated on add but no removal UI yet. When implemented, must sync `SCENE_PATHS`.
- **Multiple project files / "Save As"**: Currently hardcoded to one file. Add file picker later.
- **Graph persistence**: The visual node graph (`Graph` struct) isn't saved because it has no content yet. Will need saving when the node editor is populated.
- **Error reporting**: Load failures (missing ISF files, corrupt save) are logged via `tracing::warn` but not shown in the UI message console.
- **Version migration**: `ProjectData.version` is checked on load. Future schema changes can add migration logic keyed on version number.