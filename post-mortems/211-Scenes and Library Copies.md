# Scenes and Library Copies

*2026 October 25*

*Status: the storage half implemented (phase 3: several scenes per project, owned library copies, the user's library, export and import of a scene - `document/store.rs`, `document/copy.rs`, `document/scene_file.rs`). What makes a scene usable inside another - its interface, compiling it as a called function, scene kinds beyond graphs, promoting to the library - waits for the runtime redesign and PinSemantic.*

What a scene is in the data model, and how a project relates to the scenes and node definitions it takes from the global library.

## Alternatives considered

**Copied into the project with an update badge, vs. live links to the library.** The original wish was "link my LED address constant in all projects and change it in one place". Live links make an old show change silently when the library changes, and a project sent to a friend lacks the global scenes; pinned versions with opt-in updates and a per-reference choice were the other options offered. The user chose copies, since scenes and node definitions (ISF included) are cheap to copy: a project is always valid and self-contained, each copy records its origin, and a non-modal badge offers the library's newer version; accepting is an undoable edit. The accepted cost: the LED-address case becomes one badge per project, and a node author editing a library ISF no longer sees it hot-reload in an open project (an "auto-update unmodified copies" setting is planned for them). Owning its copies also fixes the definition-rename problem in `Node Identity.md`.

**Scenes start local and move freely, vs. choosing local or global at creation for good.** Asking at creation is a question every time; a scene only later found reusable would be copied by hand. Scenes start local; promote to library and fork back are always available, and a scene's identity is a uuid, never its path.

**A scene is anything with an interface that compiles to a `DataGraph`, vs. a scene is a graph.** The user pointed out that scenes will be authored as timelines, layers or 3D worlds too. `struct Scene { id, name, origin, pinned_thumbnail, content: SceneContent }`, with `enum SceneContent { Graph(..), Layers(..), .. }` holding each kind's data and a `SceneKind` trait carrying the behaviour (`interface()`, `to_data_graph()`). An enum rather than `Box<dyn SceneKind>`: the set is ours and closed, serde maps it onto a `kind` field for the generic Loro translation without `typetag` (avoided for commands too, `177-Command and Edit.md`), and matches stay exhaustive. The interface is computed by each kind, never stored, since a graph scene already declares it through its Graph Input / Output nodes. `Edit` follows the same split: `Project` plus one group of edits per kind.

**Export and promotion without history.** A `.coollab-scene` file (the scene, every scene it instances, their definitions, assets and a thumbnail) and a library item are a copy of the scene's state into a fresh document, so they don't leak what was deleted from the scene, such as a personal image. Pack as .zip offers the same, and the bug report defaults to it.

## Decided while building phase 3

**What phase 3 builds, vs. what the runtime redesign does.** The runtime plan (a `Module` of functions, scenes called rather than inlined, a `SceneFormat` contract, the `coollab-scenes` catalog) refines what a scene is. Phase 3 took only what is costly to change once projects exist on disk: several scenes per project, owned copies, a stable identity for library entries, and the scene file. A scene's interface, a scene used as a node, scene kinds and the crate split wait for it: an interface invented before PinSemantic would be invented twice, and placing a scene as a node now means inline expansion the runtime plan deletes.

**One map for authored scenes and library copies, vs. two.** In the runtime plan an ISF is a scene like any other, so a project's copies and the scenes the user authors are entries of one map, each with its kind (`graph`, `isf`): one place for provenance, updates and export. The UI lists only the authored ones; a copy is reached through the nodes that run it. The nodes menu never lists the project's own copies or says which library an entry comes from. *(Phase 5 adds a Project place next to the Library, listing what the user imported; the copies stay shown nowhere - `208-Project Assets.md`.)*

**Copies never update by themselves, vs. a setting that follows the library.** "Auto-update unmodified copies" (above) would update every copy, since none can be edited in Coollab, and a Coollab update shipping a changed ISF would then silently change old shows. The user chose a badge on the node, with Update (and Update every node from the library) as an undoable edit, even while writing ISFs. Following the library live, for live coding, is deferred, per scene. *(Built in phase 5: a per-scene "Follow its origin" toggle, off by default - `208-Project Assets.md`.)*

**A library entry is named by its library and its path, plus a content hash, vs. a uuid written into each ISF.** A uuid would survive a rename made while Coollab is closed, but means writing into users' files. A project owns its copies, so a rename only loses the update badge, never a node.

**Each scene contained in the document, vs. one flat map of nodes with a `scene` field.** A flat map makes moving a node to another scene one field write that keeps a teammate's concurrent edit. Rejected: other kinds of scene keep their own structure under their scene, exporting, deleting and undoing work on one subtree, and one scene is one compilation unit in the runtime plan. Moving nodes is a removal and an addition under the same ids, losing a rare concurrent edit as undoing a deletion does (`209`). The user found the conflicts unlikely, and preferred scenes contained.

**An edit's preconditions relaxed.** An isolated node before `RemoveNode`, and an empty scene before `RemoveScene`, existed so each edit had one inverse (`177`); Loro's undo needs none, so removing a node removes its wires and removing a scene its subtree. `AddWire` still needs a free input: wires are keyed by input, and a second would silently replace the first.

**A user library entry shadows a shipped one at the same place, vs. both listed.** Users don't need to know where an entry comes from; the user's takes precedence, as in the runtime plan's catalog. The shipped one stays findable by its id, for the copies made from it.

**The `.coollab-scene` file as versioned JSON5, vs. a Loro snapshot.** *(Phase 5: a zip of that JSON5 and the files the scene uses - `208-Project Assets.md`.)* The plan said a snapshot of a fresh document. A file of the scene's state with no history is the same content, and through `persistence` it is readable and migrates like the other files. Adding it to a project gives every node and scene a fresh id, so one file can be added twice, and shares an identical copy the project already holds.
