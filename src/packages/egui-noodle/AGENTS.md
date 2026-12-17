# egui-noodle

A generic node-graph canvas for egui: nodes, pins and wires the application owns and fills, the canvas a view over them reporting what the user did.

## Rules

- **All of Coollab's coding guidelines apply in full** - `guidelines/GENERAL.md` at the repo root.
- **Nothing in here may know about Coollab** - no `LibraryEntryId`, no ISF, no slot types, no dependency on a crate of Coollab's domain: what a node is and what its pins carry are the editor's, which the canvas draws through `NodeContent`. A generic helper crate of the workspace (`utils`) is fine. The check is the standalone example: `cargo run -p egui-noodle --example demo`.
- `docs/shortcuts.md` is user documentation. Update it alongside any gesture that adds or changes a binding.
