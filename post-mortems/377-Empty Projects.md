# Empty Projects

*2026 December 19*

A project had to keep at least one node graph or particle scene. Deleting the last one was refused, and opening a project added a "Scene 1" whenever it had no graph. When the Switcher became placeable like any scene, the rule came up again: a project holding only a Switcher was refused nothing but got a graph added on its next open. The user decided (2026-12-19) that a project may hold no scene at all.

## Alternatives considered

**No scene allowed, vs at least one graph, vs at least one scene of any kind.** The rule was never a guarantee: two sessions each deleting a different last scene merged into an empty project, which only the fill on open patched. Nothing needs a scene to exist: the scene the canvas shows is an `Option`, and the commands that need one (the nodes menu, the export) are already unavailable without one. "At least one scene of any kind" would only have moved the refusal and kept the patch. With no rule, the last scene is deleted like any other and undo brings it back. Without a scene, the canvas shows "This project has no scene" and the add-scene buttons (`scene_bar::show_no_scene`), and the preview shows no hint.

**Only a new project gets "Scene 1", known where it is made, vs whenever it has no scene, vs when its document holds no operation.** Kept as "whenever it has no scene", an emptied project would get a graph back on every open, and two sessions opening it at once would each add a "Scene 1". A new project is made by `Opened::new` alone, which says so (`Opened::is_new`); a project read from its folder never is, so one whose scenes were all deleted opens empty. Rejected: guessing from the document, `LoroDoc::len_ops() == 0`. It counts only the operations after a shallow snapshot's root, so a project written as one (the bug-report project, `new_project_files`) may read as empty and get a "Scene 1" beside its scenes, and a folder whose every segment failed to read would get one written into it.
