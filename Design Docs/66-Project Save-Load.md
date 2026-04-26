# Project Save/Load

*2026-04-08*

Auto-save project state on close, auto-load on open. Single file containing scenes, blackboard variables, and output configs.

## File Format: JSON5

### Alternatives considered

- **JSON** — No comments, no trailing commas. Trailing commas matter for git diffs (adding a field to a list doesn't modify the previous line). JSON is valid JSON5 so migration is trivial.
- **RON** (Rust Object Notation) — Supports comments, more Rust-native. Adds a dependency, less familiar to users.
- **MessagePack / bincode** — Binary, compact, fast. Not human-readable, not editable. Overkill for this data size.
- **TOML** — Bad for deeply nested data like `OutputKind` enum variants.

### Chosen: JSON5

- `json5` crate speaks serde, already handles both read and write
- `json5::to_string()` produces pretty-printed output with trailing commas and unquoted keys out of the box
- Human-readable: users can hand-edit project files, add comments
- `serde_json` is not needed at all since json5 handles everything

## What to Save: Scene Paths, Not Compiled Graphs

### Alternatives considered

- **Serialize `RuntimeGraphDesc`** — Would require adding serde to ~24 types transitively, including 3-4 types containing non-serializable wgpu types (`ShaderSource`, `TextureFormat`, `FilterMode`). Requires custom serde impls or `#[serde(skip)]` hacks.
- **Save scene source paths and recompile on load** — Simple, robust, no wgpu serialization needed. Compilation is fast enough for startup.

### Chosen: Save paths + recompile

The compiled graph is a derived artifact. Saving the source paths means the save file is small, and ISF changes are picked up on reload. The trade-off is a small compilation cost on startup, which is negligible.

## Deterministic Variable IDs

Variable IDs in the Blackboard are `"display_name@suffix"`. Originally the suffix was `rand::random()`, meaning IDs changed on every compilation and saved values could never be restored.

### Fix: FNV-1a hash of `(isf_name, variable_NAME)`

- Stable across compilations of the same ISF file
- Uses a hand-rolled FNV-1a hash (`stable_hash_two_strings` in `utils`) instead of `DefaultHasher` because Rust's `DefaultHasher` is explicitly not guaranteed stable across versions
- The separator byte `0xFF` between the two strings prevents collisions between e.g. `("ab", "cd")` and `("abc", "d")`

## Blackboard Restore Ordering

`apply_to_runtime()` calls `clear_non_system_variables()` then registers variables with default values from the compiled ISF. Saved values must be restored *after* this, not before.

Flow: load scene paths -> recompile scenes -> `apply_to_runtime()` (registers defaults) -> `restore_values_from(saved_blackboard)` (overwrites with saved values).

The saved blackboard is stored in a `SAVED_BLACKBOARD` `OnceLock` static so it can be consumed by the `App` component initializer after `apply_to_runtime()`.

## Lock Safety in `save_from_globals()`

All three locks (`SCENE_PATHS`, `BLACKBOARD`, `OUTPUT_CONFIGS`) are acquired, cloned, and immediately released before any file I/O. This avoids holding locks during slow disk writes and prevents deadlocks with the render thread.

## File Location

`coollab_project.json5` next to the executable (`current_exe()` parent directory). Simple and predictable for a desktop app. Falls back to current working directory if the exe path is unavailable.

## Future Work

- **Scene removal**: `SCENE_PATHS` is updated on add but there's no removal UI yet. When implemented, it must sync `SCENE_PATHS`.
- **Multiple project files / "Save As"**: Currently hardcoded to one file. Could add file picker later.
- **Graph persistence**: The visual node graph (`Graph` struct) isn't saved because it has no content yet. Will need saving when the node editor is populated.
- **Error reporting**: Load failures (missing ISF files, corrupt save) are logged via `tracing::warn` but not shown in the UI message console.
- **Version migration**: `ProjectData.version` is checked on load. Future schema changes can add migration logic keyed on version number.
