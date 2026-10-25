# Scenes and Library Copies

*2026 October 25*

*Status: decided, not yet implemented. Comes after the project document (`207-Project Document and Sync.md`).*

What a scene is in the data model, and how a project relates to the scenes and node definitions it takes from the global library.

## Alternatives considered

**Copied into the project with an update badge, vs. live links to the library.** The original wish was "link my LED address constant in all projects and change it in one place". Live links make an old show change silently when the library changes, and a project sent to a friend lacks the global scenes; pinned versions with opt-in updates and a per-reference choice were the other options offered. The user chose copies, since scenes and node definitions (ISF included) are cheap to copy: a project is always valid and self-contained, each copy records its origin, and a non-modal badge offers the library's newer version; accepting is an undoable edit. The accepted cost: the LED-address case becomes one badge per project, and a node author editing a library ISF no longer sees it hot-reload in an open project (an "auto-update unmodified copies" setting is planned for them). Owning its copies also fixes the definition-rename problem in `Node Identity.md`.

**Scenes start local and move freely, vs. choosing local or global at creation for good.** Asking at creation is a question every time; a scene only later found reusable would be copied by hand. Scenes start local; promote to library and fork back are always available, and a scene's identity is a uuid, never its path.

**A scene is anything with an interface that compiles to a `DataGraph`, vs. a scene is a graph.** The user pointed out that scenes will be authored as timelines, layers or 3D worlds too. `struct Scene { id, name, origin, pinned_thumbnail, content: SceneContent }`, with `enum SceneContent { Graph(..), Layers(..), .. }` holding each kind's data and a `SceneKind` trait carrying the behaviour (`interface()`, `to_data_graph()`). An enum rather than `Box<dyn SceneKind>`: the set is ours and closed, serde maps it onto a `kind` field for the generic Loro translation without `typetag` (avoided for commands too, `177-Command and Edit.md`), and matches stay exhaustive. The interface is computed by each kind, never stored, since a graph scene already declares it through its Graph Input / Output nodes. `Edit` follows the same split: `Project` plus one group of edits per kind.

**Export and promotion without history.** A `.coollab-scene` file (the scene, every scene it instances, their definitions, assets and a thumbnail) and a library item are a copy of the scene's state into a fresh document, so they don't leak what was deleted from the scene, such as a personal image. Pack as .zip offers the same, and the bug report defaults to it.
