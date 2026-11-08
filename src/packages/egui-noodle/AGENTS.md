# egui-noodle

A generic node-graph canvas for egui, meant to be published on crates.io on its own one day (`publish = false` until then).

## Rules

- **All of Coollab's coding guidelines apply in full** - `guidelines/GENERAL.md` at the repo root.
- **Nothing in here may know about Coollab** - no `SceneInLibraryId`, no ISF, no dependency on any other workspace crate. The check is the standalone example: `cargo run -p egui-noodle --example demo`.
- `docs/shortcuts.md` is user documentation. Update it alongside any gesture that adds or changes a binding.
