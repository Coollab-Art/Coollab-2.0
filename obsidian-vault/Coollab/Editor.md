The Coollab app itself - the node-graph authoring UI. We are starting the first real pass on it; everything that exists today is a proof-of-concept.

## Framing

- `src/apps/editor` **and** `src/apps/editor-dioxus` are throwaway prototypes. Nothing in them is to be preserved or copied by default - including the parts that "work", like the dioxus runtime-sharing model. Read them for *what problems showed up*, not for *how they were solved*.
- Optimize for a high-quality long-term design, not for minimal churn. Big refactors of [[Compiler]] and [[Runtime]] are expected, not exceptional - the editor is what will finally put pressure on their unsettled parts.
- First-pass goal: author [[Scene]]s - generator, post-process, transition, [[Blend Mode]] - by connecting nodes.

## Engine work the editor will force

- **Sharing the [[Runtime]]** - open, to be redesigned. `editor-dioxus` is the only place this was ever worked out: one global `Arc<Mutex<Runtime>>`, one render thread per output surface, hand-documented lock ordering, `try_lock()` from the UI so it never stalls on the render thread. Recorded as prior art *and as the thing we are questioning* - that shape already produced the freeze in `60-Lock Contention and Image Preloading.md`. Open:
	- Does the UI ever touch the Runtime directly, or does it only exchange messages with a thread that owns it?
	- One Runtime for all outputs, or one per output? Where do [[Render Output]]s and the embedded preview fit?
	- Where does compilation run, and what exactly does it hand over? (`RtFunctionDesc` is already the boundary - see `135-Dtn Nodes and Compiler Phases.md`.)
	- How does this interact with the [[Task]] system, which wants GPU access for [[Thumbnail]]s at the same time as rendering?
	- Ties into [[Incremental compilation]] (recompile is destructive today, so any graph edit resets [[Feedback]] loops) and [[Graph Warm-Up]].
	- The first pass answered this only *provisionally*, to get a preview on screen: the `Runtime` sits in the editor's own state, shares the wgpu device egui draws with, and both compilation and the graph's render run on the UI thread right before egui. None of the questions above are settled by that - it is the simplest shape that works, pending the [[Task]] system. Rationale in `173-Editor Graph Preview.md`. Two pains it already makes concrete:
		- `set_rt_function` clears the texture pool and rebuilds everything, so *every* graph edit restarts the whole render - and compiling an ISF stalls the UI thread while it happens.
- **Pin semantic** - see the section of the same name in `Roadmap Dev.md`, which is the densest existing material. There is no role or semantic field on a pin today: roles are recovered by *name convention* (`inputImage` means post-process in `nodeslib.rs`; `startImage`/`endImage`/`progress` means Transition to the [[Linker]]). This is the natural place a real concept slots in. Covers [[Time]], [[Render Size]], the `progress` pin of a [[Transitions]] node, and effect roles generally. Sub-questions already written up: Ambient (auto-filled) pins vs Role pins, and whether semantics live on the DataGraph only or also on the IrGraph.
	- Related: [[Time]] is emitted today by grepping the shader source for the keyword (acknowledged false-positive `TODO` in `isf/inputs.rs` and `shadertoy/mod.rs`), and [[Render Size]] is an atomic source node rather than anything semantic.
- **[[Node Identity]]** - already flagged a release blocker; the editor makes it acute, since save/load and incremental-compile cache keys both need it.
- **[[Variable]]** - clunky in places. Refine it against real usage rather than in the abstract; the roadmap already lists the known pain points and the three-tab view.

## Upcoming features to design *for*

Design each first-pass decision so these stay possible. Each links to where the material already lives.

- **[[Task]] system** - everything that must happen off the UI thread. The editor should open as fast as possible and fill in behind: loading every node, then parsing and compiling the ISFs. Also background [[Thumbnail]] rendering, node hot-reload at low priority, and autosave. Key question: how to share GPU resources as efficiently as possible across all of that, and how to cache/share the compilation of an ISF *including* the compiled GPU objects. Currently only ~5 lines in `Roadmap Dev.md`.
	- **Debug Viewer for tasks** - see every running and finished task, including the invisible ones. Part of the wider Debug Options system.
	- The image/gif effect-preview code (`169-Effect Previews.md`, plus quick-and-dirty work on a branch) is the seed for auto-generated thumbnails.
- **[[Serialization]] / [[Scene]] export-import** - [[Scene]]s save separately from the project so they can be reimported elsewhere. Local (this project only) vs Global (all your projects). Precompiled or not, preparing for the [[Marketplace]]. Should compilation artifacts be cached to disk to speed up project loading?
- **Nodes menu** - see [[Nodes Menu, Categories]] and [[Thumbnail]].
	- A thumbnail for everything, auto-generated or a manual icon where that reads better.
	- **Auto-classification** into Generator / Post-Process / Transition / Blend Mode, applied uniformly to builtin nodes, ISFs, *and* user-created scenes (which appear in the menu as ordinary nodes) - see [[Automatically assign a category to nodes]]. Concrete payoff: the [[Switcher]] wants a Transition, so its dropdown lists every node classified as one, user-made scenes included.
- **Going inside a composite node** - see the same idea in [[IrGraph and OpList]] and the fixed-UI-vs-zoom debate in [[Image Switcher (Launchpad Node)]]. Zoom in and out of it like TouchDesigner? Breadcrumbs at the top? Both?

## Nodes for the first pass

- Each ISF, from a curated builtin selection - the basic post-processes, noise generators, some transitions. Avoid all-in-one ISFs that already are a complete scene.
- The generic 3D-model import node ([[Assimp]]), created automatically when a model is dragged and dropped.
- The 3D renderer choice as its own node (PBR deferred, wireframe - see [[3D Renderer]]), and the orbit camera ([[Camera 3D Variable]]).
- Useful IR nodes: load image, and the image utilities (resize, image size, flat color, side-by-side).
- [[Feedback]] / frame history.
- Math expression.
- Graph Input - how a scene receives its `inputImage`, a transition's `progress`, and its exposed parameters. See [[Pure Node Inputs]].
- [[Text]] - and its extras: float-to-text, text template, the per-character animators.
- Constants and [[Variable]]s of all types.
- Editor-only non-compute nodes: comment / sticky note, reroute.
- A hidden **Advanced** tab holding the remaining IR atomics and the low-level composites (fullscreen pass, bind groups, pipelines, ...).

## Features to revive properly

These exist in the [[Compiler]] but need review and tests before they reach the nodes menu. Treat as a distinct workstream, not as first-pass scope.

- [[Video Playback]] and [[Webcam]].
- Audio reactivity: audio input, FFT, volume, per-channel - see [[Audio]] and [[Audio Analysis]].
- [[ShaderToy]] import.
- The [[Layer]] stack. `link.rs` is commented out pending the redesign in [[Layer]], so this is blocked on that question being settled first. (The [[Switcher]] half is no longer: `compile_switcher.rs` is gone, replaced by `NodeConfig::Switcher` in `ui_graph` - see [180-Switcher Selector and Transitions](../../post-mortems/180-Switcher%20Selector%20and%20Transitions.md).)
- Date, [[Frame Index]] and [[Render Size]] as user-visible source nodes - which is entangled with the Pin semantic question above, so it may not stay a node at all.
- The [[Text]] extras: the per-character animators have no graph tests and no composite that reaches them (`DtnText` exposes no rich-text input pin), and only float-to-text exists among the value-to-text conversions.

## Window layout

The shape the UI is heading for. A current best guess - expect it to evolve.

- Tabs across the top for every currently open [[Scene]].
- A preview of the current scene. You can open additional preview panels and **pin** each to a specific scene, so several scenes stay visible at once.
	- These want to become their own OS windows eventually - see the multi-window design in [[Render Output]].
- Ctrl+Space pops up the "folder explorer" (like Unreal) to browse all scenes and open one.
- An Inspector panel showing the parameters of the currently selected node / thing.
	- A placeholder today - it has a tab and no content. `gradient_editor.rs` is dead code (`#[allow(dead_code)]`) waiting on it: a gradient parameter is what gives that widget a home again.
- Right-clicking the nodes canvas opens the nodes menu, **centred on screen** rather than at the pointer.
	- The switcher's "+" menu stays anchored to its button instead, since it belongs to one node. Worth revisiting if the two conventions feel inconsistent in use.
- This layout is what settled the docking-library choice - see `172-Editor UI Libraries.md`.
- Tab names are Nodes / Inspector / Preview, provisionally. "Canvas" was preferred for the graph tab - it says *this is where you make your creation* - but in art software (Photoshop, Krita, Procreate) "canvas" means the picture itself, which here is the adjacent Preview tab, so the label would point at the wrong panel of the two. Revisiting it means renaming Preview to something that doesn't compete ("Render"? "Output"?), and renaming our own internal use of "canvas" - `egui-noodle`'s `Canvas` type.
- The node canvas is [[egui-noodle]], our own crate; its open items live in that note.

## Editor internals

- Split `AppState` (`app_state/mod.rs`) into the editor's own state - document, history, node graph, palette, Debug menu, `Runtime`, [[Blackboard]], dock state, command queue, server - and the window side - winit `Window`, wgpu `Surface` and its configuration, `egui_winit::State`, `egui_wgpu::Renderer`. Planned soon.
	- Today `AppState::new` needs a real window, and `render` builds the whole UI in one closure over both halves, so the editor cannot exist without a window. That blocks `egui_kittest` tests of the editor (the `command/tests.rs` harness already runs commands against a bare `egui::Context`, but not the UI), a truly [[Headless]] editor (`--hidden` still creates a window), and the [[Coollab Player]] / web builds.
	- Open: does the `wgpu::Device` belong to the editor state (the `Runtime` renders with it) or to the window side (the surface is configured with it)?
