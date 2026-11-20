# Graph Scenes

*2026 November 20*

A scene the user built was not a scene: a `UiGraph` declared no interface, its output was whichever UiNode was last selected alone, and it could not be placed in another graph, since only file scenes had a `CallableScene`. Now Coollab's graph is a scene format like the others: Input and Output UiNodes declare its interface (`graph_interface`), `build_scene_graph` lowers it with its inputs declared as parameters and its Outputs as outputs, and every graph scene of a project is placeable in any other, a cycle refused.

## Alternatives considered

**A `SceneFormat`, vs an editor path of its own.** The editor could have compiled a nested graph scene itself, the way it already lowered the root. Made a `SceneFormat` (`GraphScene`), it is placed, bound and compiled once per binding through `Interface::placement` and `CallableScene` exactly as an ISF or a built-in is (`260-Generic Interfaces.md`), so a graph scene fits Filter's predicate slot with no special case: a graph with a Number Input `x` and a Bool Output is the first predicate the real app offers.

**`SceneFormat` split from `FileFormat`, vs one trait.** `SceneFormat` joined a format's file half (`recognizes`, `read`, a source that is `Hash + Eq + Serialize`) to a scene's half (its interface and `build_graph`); a graph scene and a built-in have no file, and implemented the file half with stubs. Now `SceneFormat` is the scene half every scene implements, and `FileFormat` the file half only file formats add.

**The UiNode kinds in `coollab-formats`, shared by the document and the format, vs two copies.** The editor's document stores `UiNodeKind` (Scene, Input, Output, Value, InheritedInput) and `ui_graph` lowers from the same type, so a field added to a kind reaches both. Kept in the editor, the format would need its own copy and a translation that drifts.

**Each kind a Loro map edited field by field, vs one value.** Stored whole, a peer relabelling an Input while another changed its type would lose one edit; `authored` (the Loro key kept for saved documents) is now a map of `kind` plus one key per field. A document written with the old single value still reads, and becomes a map on its first edit.

**A slot id minted from the label once, vs a random id.** A slot id must survive a rename, since a parent's wires name it, so it is minted when the Input is created (`mint_slot_id`) and never follows the label after. Minted from the label rather than at random, so that a predicate's Input `x` finds a table's column `x` by id (`262-Function Slots.md`'s fit reads ids); a clash takes a suffix (`x_2`), also on paste.

~~**An Input's default is its editing spec's default, vs a field of its own.** `InputSlot` already holds its default in its editing spec; a second `default` field would let the two disagree. A Value holds its value the same way, so converting between a Value and an Input keeps it (until step 7's `EditingSpec` splits it out, `TODO(Slots)`).~~ *(Since step 7 of the slots plan, `EditingSpec` is presentation only and `InputSlot` holds its `default` apart; an Input's default and a Value's value are the value set on an input of their own no wire feeds, `OWN_VALUE_SLOT`, shared by both kinds so a conversion keeps it.)*

**A cycle refused when the edit is made, vs only when compiling.** `Edit::AddNode` and `Edit::SetKind` refuse placing a scene in itself, directly or through others (`verify_places_no_cycle`), with an error naming the scenes. Two peers' edits can still merge into one; then each scene of the cycle fails to load with an error naming it, instead of a compile that never ends.

**The inherited roles a graph reads predicted from its UiNodes, vs read from its compiled module.** A call's arguments come from the callee's interface before the callee compiles, and role parameters are positional, so the interface must list them up front: each placed scene's roles, the render size where an image input is left unwired, the clock for a fixed update rate, and each Time, Date or Render Size Input (`inherited_roles`), counting only the UiNodes an Output depends on, since the lowering builds no other. The prediction is checked: `build_scene_graph` errs, as our bug, when its lowering read a role the interface leaves out (`verify_reads_only_declared_roles`), instead of each call passing one argument too few and failing far away. Rejected: reading the roles off a dry lowering - one source, no prediction - since a graph that does not build yet (an Output wired nothing) would then have no interface, and every UiNode placing it would lose its pins while the user builds it. A child's inherited pin wired in the parent is not forwarded.

**Not done.** Inputs are sorted by label, not ordered and grouped by the user (section K's inputs list); a graph scene's Inputs cannot be generic yet; copying a UiNode that places a graph scene does not carry the scene into another project (`TODO(Editor)` in `scene_file.rs`).

*(Since `268-Coollab-Format Snapshot Tests.md`, snapshot tests cover graph scenes - a graph's own UiNodes, one placed in another with its Input wired, a Filter's predicate (`coollab_tests/`); `ui_graph`'s unit tests and the editor's, which were their only coverage, stay as tests of the logic they check.)*
