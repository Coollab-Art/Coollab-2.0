[Figma](https://www.figma.com/design/nyRQqzg2dbhmncXGvWJxGe/Blackboard---Scenes---Timeline---Launchpad?t=RPKi6uxFZh6M9HZ5-1)

- [ ] Start designing a Media Grid like in Resolume (the `Launchpad`). Maybe the blackboard should not only contain floats, but also an image selector? Or do it the other way around, current Coollab = one scene, and the Launchpad allows you to switch between scenes

## Use cases 
- [[Multiple scenes on the same screen]]
- [[Timeline]]
- [[Image Switcher (Launchpad Node)]]

## Ideas

Scenes are a nice building block that will then be reused everywhere. For example the Timeline is a Scene, that puts other Scenes on a timeline. The Launchpad is also a Scene, that puts other Scenes in a grid like in Resolume.

The _timeline_ controls the sequencing of _scenes_. Scenes are independent of one another (even though they can share a few variables like color palettes); they don't know about each other's existence and the compositing between them is minimal: just your typical blending options. The fact that we can have multiple scenes is just here to account for the fact that we might want unrelated sequences one after the other in our video. This could be fully done within one scene by masking some modules depending on the time, but the UI is gonna much friendlier to use with a timeline. If you want complex logic between your "things", then want you want is to composite _modules_ inside a _scene_. (TODO allow to, in one click, turn seperate scene into just one, by adding a blend controlled by time in the new merged scene).

Time is nothing too special; outside of the _timeline_ it shouldn't be a special variable: for example if we want to give a movement to our camera over time, this would be in two steps: create a curve / animation that describes the position of the camera as a function of a given value, and then input time as that value. This allows to change it for debugging purposes (replace time by a slider temporarily), or decide if we want to control the camera based on something else (e.g. the position of another object in the scene, or a noise value (which itself could be based on time)). This also allows, from a code perspective, to not depend on the details of the implementation of time, because in the future when we have a timeline there will be different notions of time (local vs gloabl and relative vs absolute).

A scene is not necessarily a texture, it injects code (which most of the time is just gonna bind and read a texture)

- [ ] UI inspiration: https://youtu.be/Y3d8jR_IwYw?t=5577
- [ ] "Post-processing" scenes, they would have an input placeholder image, and do a regular Coollab graph on them. We could them put these scenes in the timeline, as "effect" layers. This would be the perfect scene format to then export for shadertastic. We could also do "transition" scenes, that take two images and a progress percentage. And blend scenes to create custom blend modes. This joins the concept of "Nodes group", we probably don't need groups if we have scenes. We need a default test image, that all post-processing scenes will apply to while you are previewing the scene. Something like Smode's LUT Visualizer. We can also put these scenes in a column of the launchpad, as an effect layer (https://youtu.be/juRvX4XtOkk?t=206)
- [ ] If a scene really is a node group, then we need to have all types of inputs and outputs, because we might want to create float->float functions, etc.
- [ ] Scenes can have "Exposed Parameters", on top of the main inputs that define what type of scenes they are (image, post-process, transition, blend mode). These parameters will be available when instancing the scene inside other scenes, or when exporting the scene (as a webgl program, as a godot shader, as a compiled scene to run in the Player, etc.). We can instantiate a scene several times, and have different parameter values on each instance.
- [ ] By default all parameters that are not already plugged inside the scene should be exposed? And then we let the user hide or rename some?
- [ ] CTRL + Space to open Scene Selector ? Like content drawer in unreal. Because the Scene Selector is not something that we want to see all the time, just when we need to switch to another scene. It would list all the scenes of the project. But it's hard to discover for first-time users. Maybe once they create a second scene (using the + button in the tab bar) then the browser shows up (and shows the shortcut to hide / show it?)
- [ ] When user closes the last scene, automatically open the sene selector panel / scene creation if they have no scene yet
- [ ] To create a new scene, it would be nice to have a + button in the tab bar (Rename "Nodes" as "Scene 1"?). Then this button opens the Scene Creation window (cf [Figma](https://www.figma.com/design/nyRQqzg2dbhmncXGvWJxGe/Blackboard---Scenes---Timeline---Launchpad?node-id=1-2&t=RPKi6uxFZh6M9HZ5-1))
(NB: ImGui has a function for this!!
```cpp
// User helper to append/amend into a dock node tab bar. Most commonly used to add e.g. a "+" button.
bool ImGui::DockNodeBeginAmendTabBar(ImGuiDockNode* node)
```
![[142c13bb-eff2-4174-acec-3d344bdd7bae.png]]
![[b9a95a01-b57d-4460-92ff-a2044668e78f.png]]
- [ ] Rename a scene by right-clicking or F2 on the tab, and in the "content drawer"
- [ ] Control the resolution of each scene independently (with a "limit render size" for each scene) so that we can only limit the ones that lag
- [ ] In multi-output, choose the framerate of each output window independently, so that we can adapt to the refresh rates of the various screens
- [ ] Write many transitions between scenes

- [x] ~~Separate 2D and 3D scenes? This would limit the number of nodes in the nodes menu.~~ But in the 3D scene we still need 2D nodes (e.g. to create a 3D shape by extruding a 2D shape, or to apply a 2D texture on the 3D shape). And it would complexify the software if we have two different kinds of scenes.
- [ ] Scenes also allow to handle multiple output windows. We could have a dedicated window for that, which allows you put scenes and plug them into various outputs (window, spout, NDI, LED). By default it would be configured to have one main scene, that goes into one output window. You can send the same scene to several windows, or one scene per window.
- [ ] Having several scenes allow them to each have their own camera. No more conflicts when having multiple "scenes" in the same graph that we switch with a Multi-Select node.
- [ ] Individual nodes are also Scenes. For example if we want to instantiate a Blend scene in our timeline (or in a regular node graph), we could use any Blend node, or a custom Blend Scene created by the user
- [ ] How do handle time? There is both local time (starts at 0 when the scene begins on the timeline) and global time (starts at 0 at the beginning of the timeline); both can be absolute (expressed in seconds), or relative (expressed as a fraction between 0 and 1 the corresponds to the advancement in the scene / timeline).
- [ ] Simplify the amount of boilerplate coded we need to write to create a new Module
- [ ] When each Scene has a video in it, is it fast to switch between scenes ? Do we need to [[Preload]] the videos ? at least the first few frames ? How many videos can we handle ? Also, if we overlay videos on top of each other, how many can we decode at once ? Can we do more videos than the number of threads on the machine ?

- [ ] Release all of these features as Coollab 2.0, this changes the workflow / feel quite a bit!
- [ ] Update the website to showcase these new features

## Followups from [54-Switcher Node](../../post-mortems/54-Switcher%20Node.md)

- Variable namespacing across scenes: today scenes share a `/Exposed/speed` variable in the Blackboard, which is intentional. If we ever want per-scene namespacing (e.g. `scenes/<scene_name>/my_var`), we'll need a prefixing scheme.

## From [211-Scenes and Library Copies](../../post-mortems/211-Scenes%20and%20Library%20Copies.md)

- Scene kinds beyond graphs (layers, timelines), and switcher cards that are graph scenes (graph scenes are placeable since `266-Graph Scenes.md`).
- Promote a scene to the library and fork it back, once a library scene can be placed; the `.coollab-scene` file then also carries the scenes it instances and a thumbnail.
- Reorder the scene tabs: scenes carry an `order`, nothing sets it but adding one.

## Design friction, from [224-Scenes as Called Functions](../../post-mortems/224-Scenes%20as%20Called%20Functions.md)

- An ISF's signature is computed twice per compile: `IsfSource::compile` parses the header for the signature, then the ISF's nodes parse it again; `SceneFormat::build_graph` gets no `&Signature`, so the parameter slots match the call's pins only because both sides call the same `signature()` - `HirCall`'s codegen check is the backstop. Pass the signature to `compile`?
- A library entry holds its source twice: `LibraryEntry::source` (what a project copies) and a clone captured by its `Scene`'s compile closure.
- A source does two jobs: what the scene is (its identity, what an update compares) and where its files are. `content_hash` has to map the files to their hashes to hash only the first; moving a library must not change a scene's version.
- Matching an asset by name forced a name on an image scene's one file (a private `"image"`): a zip of two versions of the same source shape would need no names.
- `Scene::unloadable` exists for a scene that fails before it has a source on disk (an asset missing): a second constructor beside `of`.
- A scene's compiled module is cached per `Scene`, which the project keys by `SceneId` and replaces when its source hash moves: undoing or redoing an update of the scene, or two project scenes with the same source (a library copy and an import of one file), compile from scratch. Keep the compiled scenes by source hash, held while a scene or an undo entry has that hash?
- `Interface::bind` is all or nothing: a UiNode with two generic inputs (Add columns) shows neither bound until both are wired, though the first's type is already known.
- The scene feeding an input calling it on each row (`slots::InputSlotContract::called_on_rows_of`, fed by a wire or by a placement nested in it) is fit against the types bound by two walks: `ui_graph`'s placement at compile (`place.rs`), and the editor's `UiNode::bound_types` for the dropdown and `graph.pick_scene`'s availability (`FunctionInput::fit`). Same `InputSlotContract::verify_called_on_rows`, two sources of what is bound: one resolver? [[Tables]]
- Listing a function slot's choices needs the scene library beside the document, so `GraphContent` (the canvas's content) now takes the library, and `insert_node_into_wire` hands it one only to measure a UiNode. And `Placing` (a library entry or a project scene) lives in the command module, so the canvas imports its listing from `commands::graph`. A view of "what can be placed or picked" of its own?
- A picked scene a teammate or `scene.delete` removes leaves the pick naming a scene the project lacks, shown as "(gone)" and a compile error on the UiNode; nothing offers to remove the pick or re-copy the scene from its origin.

## Design friction, from step 10b of the slots plan (graph scenes)

- A graph scene's interface lists the inherited roles its graph will read (`graph_scene.rs`'s `inherited_roles`), predicted from its UiNodes' scenes, the image inputs left to black and the update rates of their own (fixed or substepped): a call's arguments come from the interface before the callee compiles, and role parameters are positional. The lowering knows the same thing again (`HirGraph::forward_roles`); a role it reads that the prediction misses is an internal error at codegen. Read the roles off the built graph, or let a call forward its callee's roles by role rather than by position? [[Compiler]]
- A graph scene's `Scene` is derived after the projection, from the projected graph (`Document::refresh_authored_scenes`), in a second pass, scenes placed first, with a fix-up pass for a cycle: a wire is stored by the hash of its pin's path (`InputId`), so turning a graph into a `UiGraph` needs the pins its UiNodes' scenes give, which are the projection's. Wires stored by `SlotPath` would make a `UiGraph` readable from the document alone.
- Deriving one builds the whole `UiGraph` of the scene to hash it, at every commit rewiring it (`TODO(Editor)` in `projection.rs`).
- A `GraphScene` holds a clone of every `Scene` of the project, to build against: it needs only those its UiNodes place.

- An Input or Output declares a stored, minted id: pasting one beside itself mints another (`Document::with_slot_id_free_in`); a UiNode placing a graph scene carries no copy of it to another project (`PortableNodes` holds copies and tables only).

## Building a scene: deferred UX, from step 10b of the slots plan

- A phantom output link: a scene with no Output UiNode shows an empty preview with a hint today. Better: the editor takes the last image of the chain as the output, drawn as a phantom link to an Output UiNode it creates on its own. The link isn't really there, so adding a UiNode at the end of the chain isn't hindered: the link then starts from the new end. To design as its own UX.
- An Output UiNode freshly placed, nothing wired into it yet, shows a hint rather than the compile's "nothing is wired into the output" error. Placed in another scene, the same Output is an error on the UiNode placing it: should a graph scene with an unwired Output give nothing on that output instead, the way an unwired image input gives transparent?

## Design friction, from step 10b items 4-7 (Values, Inputs, the preview)


- The graph format's inputs, outputs and values take only the kinds whose CPU form it knows (`LeafType::value_encoding` in `slots`: a column's, then Color, Percentage, Time Point, Duration, Date): the kinds with a unit or a space (Angle, Length, Position...) have no form their values are held in, so the nodes menu offers no Value, Input or Output of them. [[Pin Semantic]]
- Preview a scene's output by compiling its `Scene` inside a root of one call, instead of the second lowering path the preview has today (`InputsFrom::Defaults` in `ui_graph`): one way to build a scene, the preview exercising exactly what a parent places. Not a priority.

## Design friction, from step 7 items 11-14 (Values and Input defaults as inputs no wire feeds)

- The colour widget is egui's picker, which works in linear [0, 1]: a `Color` typed past 1 comes back clamped once edited (`TODO(Color)` in `inspector/value_widgets.rs`; `Radiance` is edited as a colour plus an intensity in stops, `light_editor`), and its popup reports no release, so a picker's edits merge into one undo entry until the next command.
- ISF's per-axis Point2D MIN/MAX became one soft range over both axes (`270-Editing Specs and Authored Defaults.md`). A range per component, if a widget needs one?

## Design friction, from step 7a of the particle plan (entries, the particle scene)

- ~~A project's entries share one id, the runtime's `SceneId`: a Rule UiNode names its rule by a `RuleId`, typed apart but converted from and to the entry's `SceneId`. An `EntryId` in the editor, of which `SceneId` and `RuleId` are the two cases?~~ `RuleId` is gone: a rule is a placement of its entry's `SceneId`, `PlacedAs::Rule` telling it from a scene call, and the derived rules are keyed by `SceneId`.
- A particle scene's minimum rate is an input of its interface (`MIN_RATE_INPUT`), not an Input UiNode inside it: overridden on the UiNode placing it, never inside the scene; and since no `Value` says "none", its default when no rule asks is 1 Hz, once a frame under the 1/20 s frame-delta cap. An Optional Frequency, or an Input UiNode whose default the format derives until the user sets one?

## From step 1 of the nodes menu plan (graph templates, the Renderer archetype)

- No "Table Renderer" graph template yet: a graph's Input can't be a Bundle (an `InputDeclaration`'s slot type goes through `leaf_type`), so a graph can't take a Table. Once it can, a Table Renderer template (a Table playing `modifier.input`, an image playing `modifier.output`) lets users build particle renderers as graphs. See `282-Graph Templates.md`, `358-Renderer and Analyzer Folded into Modifier.md`.
- "Particles from Table" and "Spawn from Table" (`UiNodeKind::TableOfParticles`, of a `TableUse` each) are structurally a rule: a contribution to the particle system, counted in its conflicts, whose written attributes come from the wired Table's columns rather than fixed WGSL fields. For the particle plan: make each a built-in particle rule, an entry of the Rule kind as built-in scenes are of the Scene kind, removing the special UiNode kinds? Until then the nodes menu lists both in Particles > Spawn by hand (`intrinsic_ui_node_spot`).
- A particle renderer's Table input is filled by its particle scene while no wire feeds it, exactly what an inherited input is - yet it has its own path (`rendered_table_input`, `draws_particles`, `ParticleRole::Renderer`), and the editor draws it as inherited even when wired while the format counts the wire. A particle scene supplying its Table as an inherited value of its own (an `InheritedRole`), the renderer's input playing it, would merge the fill and the pin with Time and Render Size; only "an unwired renderer adds itself to the picture" stays a particle-scene rule. The same would serve the next scene-provided input (a 3D scene's camera)?
- `GraphTemplate` flattens archetype x type into variants (Image Generator, Image Modifier...), and `ui_nodes` picks each part's type by hand (images, but a transition's progress). A String Modifier, already planned, would want a template as an archetype plus the type it is built around, its label derived ("String modifier")?

- An unwired image input should give a custom default image, neither black nor transparent (the default test image above?), decided by the user 2026-11-22 - transparent until then.

## Design friction, from step 7c of the particle plan (packs)

- A host's interface takes the inherited roles of each pack from the pack's scene's interface (`inherited_roles` reading `scenes.interface`), which counts the pack's implicit renderer's too, though it never comes along: a role declared and never read. Exact, it would ask the pack's system what it reads, as the host does of its own.
- A pack's rules are known by a `UiNodePath` per placement (the pack UiNodes leading to them, then their own), but their unwired inputs by their own id in their own scene, so two placements share those values, and a pack's errors and warnings carry the inner UiNode's id under the outermost pack's, which the editor resolves to the pack (the outermost id). Values set per placement - a pack's rule set one way here, another there - would need keys naming the placement too.

## Design friction, from step 4b of the functions plan (the dimension generic)

- A Brick's output following the dimension still declares the 2D encoding in its `Produces::Fixed` (`bound_leaf_produces`, its `TODO(Slots)`): a slot's type follows the bound dimension (`follows_dimension`), its encoding does not. Harmless while no reader takes a Brick's output in 3D; the 3D renderer will. An encoding resolved per dimension, beside the type, would finish it?
- A family-typed default is held in its 3D form and projected to the bound dimension in three places - `Brick::graph`, the editor's `UiNode::in_bound_dimension` and the inspector - each calling `Value::as_family_member` on its own. One "an input's value in this placement" query, answered once from the interface and the bound dimension, would replace them?

## Design friction, from step 4d of the functions plan (Keyframes)

- A generic input's contract declares its parameter's unbound ValueType (`Genericity::Parameter`, `GenericBound::unbound_value_type`: a Mix's `T` reads as a Number), so any code reading `InputSlotContract::leaf().slot_type` gets a type that is not the one placed: the wiring read a colour wired into a Mix as a Number, inserting a luminance reading the codegen then refused (fixed in `wiring.rs`'s `plugged_types`, reading the pin's bound type there). Every other reader of a contract's leaf type has the same trap. A contract bound by the placement (`Interface::bind` giving bound contracts, not only `BoundTypes`) would make the unbound type unreachable where a placement exists?
- A Value UiNode of an Angle is refused ("a single value of Angle", `slots::table.rs`), so a test or a user wanting a constant angle places a Brick computing one. Every ValueType a Value UiNode offers should build?

## Design friction, from step 7a of the functions plan (bakes worth their cost)

- A callee's real signature is no longer its interface: a call passes every role its callee's compile reads past its arguments (`pass_roles_callees_read`, `PassesRoles`), and a gated container every role its bodies' compile reads, added once the callee compiled, so the positional role parameters the interface predicts (`inherited_roles`, above) are a prefix of what the callee takes. Passing roles by role rather than by position would make the prediction unnecessary (`336-Bakes Worth Their Cost.md`).
- A graph's image Output UiNode stores its image at the (scaled) render size whatever reads it: a reader composing the scene's output as a function would get it procedural from a function Output, but an image Output is always a bake, silently, with no switch of its own.

## Design friction, from step 6a of the slots plan (scene placements)

- `Document::node(id)` returns `None` for a placement nested in an input, or held off the canvas (a renderer, a bridge's step), with nothing telling the caller it asked with the wrong kind of id: several call sites failed silently until a test reached them (`370-Scene Placements.md`). A typed id telling a canvas UiNode from a placement off the canvas would make the compiler refuse those calls.
- The incremental projection (`project_node`) returns an `Option`, falling back to re-projecting the whole document, only for nestings stored by format 13 and older, for the held placements a document of format 14 or older stores on its canvas, and for nested ids.
- The clipboard and `.coollab-scene` files (`PortableNodes`) still carry every placement off the canvas as a UiNode of its own with its `Owner` (an input, the scene, a wire) and a wire into the input it feeds, the shape format 14 stored: exporting flattens what the document nests, and pasting nests it back (`command/commands/mod.rs`'s `Paste`), holding a bridge's steps back until the wires they sit in are pasted. A portable shape nesting as the document does would drop both walks and the editor's `Owner` enum.
- A wire is named two ways: by its target pin (`InPin`, how the document keys it, `HeldBy<InPin<NodeId>>`) and by its target's slot (`WireInto`, how the planner and the format name it, `HeldBy`). Going from the pin to the slot needs the target's derived pins (`GraphSource::wire_into`), so a step of a wire into an input whose pins are not known yet is left out of the plan. Wires stored by `SlotPath` (above, under step 10b) would make it one name, and `HeldBy` one instantiation.
- The editor's `GraphSource` keeps placements in three homes - its canvas UiNodes, `held` (a renderer, the steps of bridges), and the `nested` index rooted in either - and `Document::placement`, `Document::placements_in` and the binding pass each still walk them by hand; forgetting one once lost a particle scene's implicit renderer. The format has one walker its callers share, `UiGraph::outermost_placements`; a `GraphSource` storing its held placements as `UiGraph` does (a renderer, a bridge on its wire) could share one too.
- While a nested placement's pins are not known yet, the projection names its output with a made-up `SlotId` ("unknown output N", `projection.rs`'s `output_slot`), which `resolve_outputs` replaces later: a placeholder where an explicit "not known yet" state belongs.

## Design friction, from step 6b of the slots plan (the Switcher scene)

- The defaults and tables of a Switcher's placements do not converge across sessions the way a graph's do.
- `PreviewSource` grows one method per piece of preview state the commands read (`switchers_shown` the latest).

- An Input UiNode that nothing reads gets a hint on the UiNode ("this input isn't used"), the same for every type (the slots plan's section K). Forwarded inherited inputs can't be unused (they exist only because something reads them), so it concerns only Input UiNodes the user placed
- Input vs Value UiNodes confuse users: an Input's own field is a default copied onto each placement, read only while the scene is shown on its own, and a controller can't be mapped onto it (`376-Input Default Mappings.md`), while a Value's is read wherever the scene is placed. Users probably mostly want Value UiNodes, exposed as an input of the scene later: should the menu offer Input UiNodes at all? Caveats: an image Input has no Value counterpart (it gives a stand-in function, not a value), and the inherited inputs (Time, Render Size, Audio) are a third kind, neither. To decide.
