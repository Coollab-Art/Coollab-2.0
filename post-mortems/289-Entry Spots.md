# Entry Spots

*2026 November 22*

Step 3 of the nodes menu plan worked out where the menu lists each entry, `EntrySpot { main_tab, secondary_tab, group_box }` (`coollab_scenes::entry_spots`), and merged everything a UiNode can be placed from into one list, `placeable::entries`, which the menu and the function-slot dropdown both read.

## Alternatives considered

**A particle rule's boxes detected from its reflection, vs read from its categories.** Categories are authored and drift from what the rule does; the reflection already says which stages a rule has, which roles it writes and which attributes of its own. So a rule lands in every box it touches (Motion for a force or a constraint, or writing Position or Velocity; Color for Color or Opacity; Size for Radius, Size or Scale; Lifetime for a kill or writing Lifetime; a box per custom attribute), and categories play no part in the Particles layout. A spawner is listed in Spawn only, as initialising what it spawns is part of spawning: listing Spray under Motion and Color too would bury the spawners among the rules they come before.

**Every entry kept with why it can't go here (`placeable_here`), vs the list filtered by what the scene may hold.** A search that hides an entry the scene refuses reads as "no such entry"; keeping it with the reason lets step 5's search show it greyed out, while the tabs show only the placeable ones. The reason is the document's own (`Document::verify_may_place`, `verify_may_hold`), so the list never disagrees with what `AddNode` refuses.

**A library entry offered at its current version only, vs the project's copies listed too.** A project's copy of an older version only serves the UiNodes already placing it; offering it beside the library entry lists one scene twice, at two versions. Placing the library entry reuses the copy of the same version ~~(`existing_copy`)~~ (`Document::copy_edits`; since `312-Project Copy Dependencies.md` one whose dependencies also resolve as the library's do, `copy_with`, and `copy_like` for paste) and copies the new version otherwise. The function-slot dropdown had listed both, from `copies_and_tables`; it now reads the same list, and the Inspector shows a library entry as picked when the picked copy came from it.

**Spots of the project's entries recomputed after every projection, vs memoized by source hash.** An authored scene's interface comes from its graph, derived after the copies, and its metadata is outside every hash: keying a memo on all of that would cost more than `entry_spots`, which is pure and small. So `Document::refresh_spots` works every entry out again once a projection ends, never per frame.

**Tests on a blank second scene, vs an emptied template scene.** Emptying the template scene's locked UiNodes reached a state the app can never reach; a blank second graph scene is one the document allows. The test helpers act on the shown scene (`TestEditor::shown_graph`), so the first scene's template Output is no fact a test must account for.
