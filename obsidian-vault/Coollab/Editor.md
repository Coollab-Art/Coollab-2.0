The Coollab app itself - the node-graph authoring UI. We are starting the first real pass on it; everything that exists today is a proof-of-concept.

## Framing

- `src/apps/editor` **and** `src/apps/editor-dioxus` are throwaway prototypes. Nothing in them is to be preserved or copied by default - including the parts that "work", like the dioxus runtime-sharing model. Read them for *what problems showed up*, not for *how they were solved*.
- Optimize for a high-quality long-term design, not for minimal churn. Big refactors of [[Compiler]] and [[Runtime]] are expected, not exceptional - the editor is what will finally put pressure on their unsettled parts.
- First-pass goal: author [[Scene]]s - generator, post-process, transition, [[Blend Mode]] - by connecting nodes.

## Engine work the editor will force

- **Sharing the [[Runtime]]** - open, to be redesigned. `editor-dioxus` is the only place this was ever worked out: one global `Arc<Mutex<Runtime>>`, one render thread per output surface, hand-documented lock ordering, `try_lock()` from the UI so it never stalls on the render thread. Recorded as prior art *and as the thing we are questioning* - that shape already produced the freeze in `60-Lock Contention and Image Preloading.md`. Open:
	- Does the UI ever touch the Runtime directly, or does it only exchange messages with a thread that owns it?
	- One Runtime for all outputs, or one per output? Where do [[Render Output]]s and the embedded preview fit?
	- Where does compilation run, and what exactly does it hand over? (`DataFunction` is already the boundary - see `135-Dtn Nodes and Compiler Phases.md`.)
	- How does this interact with the [[Task]] system, which wants GPU access for [[Thumbnail]]s at the same time as rendering?
	- Ties into [[Incremental compilation]] and [[Graph Warm-Up]].
	- The first pass answered this only *provisionally*, to get a preview on screen: the `Runtime` sits in the editor's own state, shares the wgpu device egui draws with, and the graph's render runs on the UI thread right before egui (compiling it is a [[Task]] on the Cpu lane since `192-Task System.md`). None of the questions above are settled by that - it is the simplest shape that works; the shared-`Runtime` direction is in [[Runtime]]. Rationale in `173-Editor Graph Preview.md`.
- **Pin semantic** - see the section of the same name in `Roadmap Dev.md`, which is the densest existing material. Scene slots and compiler pins carry roles now (`248-Scenes Declare Slots.md`, `249-Role Parameters.md`); what is still open is gathered in [[Pin Semantic]]. Covers [[Time]], [[Render Size]], the `progress` pin of a [[Transitions]] node, and effect roles generally. Sub-questions already written up: Ambient (auto-filled) pins vs Role pins, and whether semantics live on the HirGraph only or also on the IrGraph.
- **[[Node Identity]]** - a release blocker for what is left of it: the variable ids of unwired pins, still scoped by a label.
- **[[Variable]]** - clunky in places. Refine it against real usage rather than in the abstract; the roadmap already lists the known pain points and the three-tab view.

## Upcoming features to design *for*

Design each first-pass decision so these stay possible. Each links to where the material already lives.

- **[[Task]] system** - exists (`192-Task System.md`); what is still to move onto it - opening fast and filling in behind (loading every node, then compiling the ISFs), [[Thumbnail]] rendering, hot-reload, autosave - and how GPU resources and compiled ISFs get shared across all of that are tracked in [[Task]] and [[Runtime]].
	- The image/gif effect-preview code (`169-Effect Previews.md`, plus quick-and-dirty work on a branch) is the seed for auto-generated thumbnails.
- **[[Serialization]] / [[Scene]] export-import** - precompiled or not, preparing for the [[Marketplace]]? Should compilation artifacts be cached to disk to speed up project loading? (Local vs global scenes and export: `211-Scenes and Library Copies.md`.)
- **Nodes menu** - see [[Nodes Menu, Categories]] and [[Thumbnail]].
	- A thumbnail for everything, auto-generated or a manual icon where that reads better.
	- **Auto-classification** into Generator / Post-Process / Transition / Blend Mode, applied uniformly to builtin nodes, ISFs, *and* user-created scenes (which appear in the menu as ordinary nodes) - see [[Automatically assign a category to nodes]]. Concrete payoff: the [[Image Switcher (Launchpad Node)]] wants a Transition, so its dropdown lists every node classified as one, user-made scenes included.
- **Going inside a composite node** - see the same idea in [[IrGraph and OpList]] and the fixed-UI-vs-zoom debate in [[Image Switcher (Launchpad Node)]]. Zoom in and out of it like TouchDesigner? Breadcrumbs at the top? Both?

## Nodes for the first pass

- Each ISF, from a curated builtin selection - the basic post-processes, noise generators, some transitions. Avoid all-in-one ISFs that already are a complete scene.
- The generic 3D-model import node ([[Assimp]]), created automatically when a model is dragged and dropped.
- The 3D renderer choice as its own node (PBR deferred, wireframe - see [[3D Renderer]]), and the orbit camera ([[Camera 3D Variable]]).
- Useful IR nodes: the image utilities (resize, image size, flat color, side-by-side).
- [[Feedback]] / frame history.
- Math expression.
- Graph Input - how a scene receives its `inputImage`, a transition's `progress`, and its exposed parameters. See [[Pure Node Inputs]].
- [[Text]] - and its extras: float-to-text, text template, the per-character animators.
- Constants and [[Variable]]s of all types.
- Editor-only non-compute nodes: comment / sticky note, reroute.
- A hidden **Advanced** tab holding the remaining IR atomics and the low-level composites (fullscreen pass, bind group layouts, pipelines, ...).

## Features to revive properly

These exist in the [[Compiler]] but need review and tests before they reach the nodes menu. Treat as a distinct workstream, not as first-pass scope.

- [[Video Playback]] and [[Webcam]].
- [[ShaderToy]] import.
- The [[Layer]] stack: a Coollab scene format (`coollab-formats`, `214-Scene Formats.md`) that lowers to a `HirGraph`; the old linker (`link.rs`) is deleted. Blocked on the question in [[Layer]] being settled first. (The [[Image Switcher (Launchpad Node)]] half is no longer: `compile_switcher.rs` is gone, replaced by `NodeConfig::Switcher` in `ui_graph` - see [180-Switcher Selector and Transitions](../../post-mortems/180-Switcher%20Selector%20and%20Transitions.md) - itself gone since the switcher left the editor until its [[Pin Semantic]] redesign.)
- Date, [[Frame Index]] and [[Render Size]] as user-visible source nodes - which is entangled with the Pin semantic question above, so it may not stay a node at all.
- The [[Text]] extras: the per-character animators have no graph tests and no composite that reaches them (`HirText` exposes no rich-text input pin), and only float-to-text exists among the value-to-text conversions.

## Window layout

The shape the UI is heading for. A current best guess - expect it to evolve.

- Tabs across the top for every currently open [[Scene]].
- A preview of the current scene. You can open additional preview panels and **pin** each to a specific scene, so several scenes stay visible at once.
	- These want to become their own OS windows eventually - see the multi-window design in [[Render Output]].
- Ctrl+Space pops up the "folder explorer" (like Unreal) to browse all scenes and open one.
- An Inspector panel showing the parameters of the currently selected node / thing.
	- It shows a selected wire's conversion, and a selected node's unwired values (Number, Percentage, Integer, Bool, Text only) and scene picks (`265-Wires in the Editor.md`).
- Right-clicking the nodes canvas opens the nodes menu, **centred on screen** rather than at the pointer.
	- The switcher's "+" menu stayed anchored to its button instead, since it belongs to one node - to reconsider when the switcher comes back to the editor with its [[Pin Semantic]] redesign.
- This layout is what settled the docking-library choice - see `172-Editor UI Libraries.md`.
- Tab names are Nodes / Inspector / Preview, provisionally. "Canvas" was preferred for the graph tab - it says *this is where you make your creation* - but in art software (Photoshop, Krita, Procreate) "canvas" means the picture itself, which here is the adjacent Preview tab, so the label would point at the wrong panel of the two. Revisiting it means renaming Preview to something that doesn't compete ("Render"? "Output"?), and renaming our own internal use of "canvas" - `egui-noodle`'s `Canvas` type.
- The node canvas is [[egui-noodle]], our own crate; its open items live in that note.

## Undo and drags

- Undo switching to the change's scene, once there are scenes ([[Scene]], `209-Undo Scope and Drag Preview.md`).

- `Document::signature` being `None` means three things: not read yet, scene missing, scene does not load. The projection reads every `None` again on every projection, as it did with the instance it replaced.
- `TestEditor` has no way to wait for one specific error: placing a broken scene surfaces its error, and wiring it surfaces another, so `a_scene_that_does_not_compile_upstream_points_at_its_node` drains `take_error` in a loop. An error log the test can query by node would say what it means.
- A visible, idle editor still redraws at the screen's rate (the winit host ignores egui's `repaint_delay`). Redrawing only when something changes would need to know whether the preview changes by itself: a walk of the compiled module for ops reading the clock, a state, a live source (audio, video, webcam, MIDI, NDI) or a pending job, anything unrecognised counting as changing. => NOT NOW, a preview is animated most of the time, so it would rarely sleep; the waste that mattered was the occluded window spinning uncapped (fixed separately). Reconsider if battery use with a static preview comes up.
- A 0.4 s hitch on the UI thread, its own work (406 ms of CPU, in `before_frame`), right after adding a 3D Rotate node on a wire - seen in a bug report on 2026 November 22. Reported again since the freeze threshold is back at 300 ms: 0.4 s of work on the UI thread, which belongs on a [[Task]] - which part of `before_frame` did it is unknown. Reproduce with the profiler (`/profile`).
- What a document change touched never reaches `EditorState`: `Document::commit_edit` drops the projection's `Changes`, so everything the editor must do after a change polls the document once a frame instead - `take_wanted` (the rules to reflect and the scenes to read on a [[Task]]), `take_interfaces_read` (the UiNodes whose `Interface` status to show again), `save_soon` comparing change counts, `revision` gates. Each is an accumulator of its own, filled at every site that changes the thing, which a new site can forget. Handing the editor what each command and each Main slice changed (the `Changes`, or a richer event list) would let one place react: arm a `Trigger`, update the statuses of exactly those UiNodes. Open: who receives it - the command runner and the Main slices both edit the document.

## Inspector widgets

- Keep the renders of the last few widgets no longer shown ([[Color Ramp]], [[Keyframes + Bezier]]), only if selecting another UiNode and back is measured to recompile visibly slowly? `editor_state::widget_renders` drops a render once its widget is hidden, which the user kept (2026-12-06): no memory held for widgets nobody sees.
	- => NO, keeping a render for every UiNode with a table: the executables' memory grows with the project, for widgets mostly never shown again.
- Lengths typed and read in display units - pixels of the export or preview resolution, cm / mm in 3D - as percentages are shown in %, never stored ([[Length Unit]])?
- A UiNode field saved in the document takes about twelve edits, which is why `QualityTrade` bundles the resolution scale and the bake setting: a field of its own each would have doubled them. One declaration per saved field, the rest derived, would make the next one cheap.
- An open Inspector render builds a single-UiNode `UiGraph` every frame, which the `scenes_translated` tests do not count: a regression there would pass them.
- Editing several selected UiNodes at once in the Inspector (deferred at the slots plan's step 10a)
