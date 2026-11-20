# Built-In Scenes

*2026 November 19*

The table operations (Keep the first rows, Sort, Filter, Add columns) are DataNodes written in Rust, and the user places scenes, not DataNodes. Now "built in" is a scene format: a `FormatSource::BuiltIn(BuiltInSource { id })` naming an entry of a registry in `coollab-formats` (`built_in.rs`), listed by the library in its "Table" tab and placed like any scene.

## Alternatives considered

**A scene format, vs a kind of UiNode beside scenes (decided with the user).** A scene stays "anything with an interface", whatever implements it, so the library lists one kind of thing and a project places, copies, pastes and saves it the same way. A UiNode kind of its own would have needed its own placement, library and document paths beside scenes - the question the Switcher raises too.

**A variant of `FormatSource`, vs one of the editor's `SceneSource`.** `FormatSource` is already a scene's source by format, what the library holds and what `PortableScene`, `NewVersion` and `Edit::AddFormatScene` carry, so placing, sharing one copy per origin, copy and paste and save and load work unchanged; a `SceneSource` variant would have needed a parallel path at each. The type was named `FileSource` and renamed once a variant read no file.

**Ids hand-written as `<tab>.<name>`, never hashed.** A project stores the id (`{"kind":"built_in","id":"table.keep_first_rows"}`), so it must never change once released. An id this build lacks loads as an unloadable scene, located at the UiNodes placing it, through the path a broken file already takes; a build that does not know the `built_in` kind at all refuses the project, accepted in alpha.

**The registry in `coollab-formats`, vs the compiler or a crate of its own.** It is one of Coollab's own formats, reaches every compiler DataNode, and sits below `coollab-scenes`, which names its type; the compiler knows nothing of it.
