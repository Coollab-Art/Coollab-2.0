A system of its own, not a flavour of [[Debug Option]] - why: `185-Debug Options.md`.

- What they share is the store of non-default values in a JSON file (`src/apps/editor/src/debug_options/persistence.rs`). Extract it when Settings is built, rather than designing it for one user now
- The v1 debug options that were really settings and belong here: framerate cap, style editor, colour themes, public exhibition mode, "allow opening any file"
- Typed values, each with a widget - reuse the `values` package's `Value` and its widgets?
- Needs migration across versions: users keep settings for years
- Built in phase 1 of the serialization plan, on the persistence core (`207-Project Document and Sync.md`). First setting: the person identity (user name plus machine id) that collaboration shows as "Jules (laptop)".
