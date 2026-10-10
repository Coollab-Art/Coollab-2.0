## Laying a solid foundation for the Editor, doing all the big systems that get more and more costly the later you do them, and that help development as soon as they are in

Ask Claude what other good dev practices / workflows we have not setup yet for the project (maybe some AI specific ?). Big cool systems that we had in v1 that we should port?

### Tasks system

- in the Monitor debug window:
  - can we make it so when we clikck on one of the columns of the table it sorts by that, and reclicking changes order? Eg i would like to sort by ID, but newest id first. And maybe sometimes i want to sort by Age, etc. Does egui have a built-in thing for that? If not maybe we should do our own very good Table widget, it will be useful in several situations.
  - on the "Main: 0 queued Gpu: 0 queued Cpu: 0 queued Blocking: 0 queued" line it's hard to read, maybe make each lane on a new line?
  - cancelling a slice did nothing, i guess it should have cancelled itself and the parent?

- Guideline: never do slow things on the UI thread. The [[Task]] system exists for that; what still runs on the UI thread, and the hot-reload and [[Autosave]] triggers still to build on it, are listed in [[Task]].
- Need the toaster notif system from Coollab v1 for progress bars

### Merge Editor branch into main

### Error logging / debug options / log file / auto-reports

- need a way to see which Coollab version people are running. (Put it in the log file, and maybe also in the window title bar? Or at least a visible info in an About box?)

- how to nicely display errors to the user in a way to ensure they will read it when it is important?

- do the log file
- will that logfile (which needs to be redirected to stdout etc for easy testing) / improved error reporting system help with tests ? And/or require tests of their own?
  - Helps through one in-process error sink, not through the log text: `TestEditor` fails a test on any error the editor surfaced that the test did not expect (`194-Editor UI Tests.md`). Today it reads the preview's error; once the sink exists, it reads that instead. Tests never parse log lines; a failing test prints the captured log for whoever reads it
  - Its own tests: internal vs user errors reach different surfaces, the log file and the console get the same entries, the bug report attaches the project without assets and only with consent. Not the format of a line
  - Error kinds as dedicated error structs recovered with `downcast_ref` (as `InternalError` is), added one at a time when code branches on one - first candidate: the export dialog offering Replace on a file that exists. A test then asserts that kind
  - automatically attached when using the "Report a bug" button (which also attaches current project file, without the assets like images, only if the user allows it)
- Button "Report bug": sends us the logs and a message from the user, and their project file

- read the TODO(Error)
- review the bail! macro, apply it everywhere if we like it (is it a good idea ? i feel like it obscures the code. But if it's standard rust practice keep it)
- setup proper error handling system
- maybe the distinction between user-facing errors and dev errors can be at the level of the Error enum : we know that some variants are for users, other for devs, and the low level function that returns the error doesn't have to know about that choice (one caveat : maybe sometimes the same error type can be shown to user or not. But maybe in that case we add a bool to that variant of the enum ?)
	- the editor has no error-surfacing UI at all: everything goes to `tracing`. An internal error (`utils::is_internal`) should be visibly distinguishable from a user error
- `dir_has_entries` should return an internal error when dir is not found / no right to read
- always return Errors; avoid `debug!`, logging, etc.; never silently ignore errors / empty-options returned by a call to a function / library
  - those logs like `debug!("Loading image from disk: {}", canonical_path.display());` should be enable by a debug option ? Or always present is fine ?
  - debug option to output the IrGraph as a standard graph format that we could then preview (we could even use a web package to preview it in-app)
  - Revisit this section of AGENTS.md, probably make a dedicated ddebug option section
> **Invest in debug tools.** They pay off later, and many of them (history viewers, registry inspectors, etc.) are also useful to power users - keep them in the final build rather than gating them behind a debug feature flag.
- also revisit the error handling section of agents.md
- guideline: error messagess should be explicit and give as much context as possible, and propose potential solutions to try (or say that it's likely a bug and should be reported to the devs)
- cleaner logging: log file inside dev dir, allways same errors in log file and console, and toast in ui in debug mode. Use that crate that allows to progressively add context to error messages (cf that video about error handling)
- make debug print also show in console
- Make a trait, impl it for `Option` and `Result`, with methods `log()`, `log_and_panick()` ??
- go ahead and fix all the simple TODOs, especially error logging (once we have that proper system in place)
- [[Audio]] capture errors: wire the `TODO(Audio) report error` sites (`runtime/src/audio/capture.rs`, `executor.rs`) through cpal 0.18's single `cpal::Error` (`kind()` + `message()`). Surface `ErrorKind::PermissionDenied` (mic access denied by the OS) and `DeviceBusy` to the user with a fix to try. Don't rely on `ErrorKind::DeviceChanged` on WASAPI yet: cpal added, removed and re-added it across 0.18.x

- Telemetry? But people don't like it. What is maybe reasonable to measure? Or have them auto-send a report on a crash, or even internal warning/error?

### Serialization

- setup backward compatibility now?
- need its own solid battery of tests?

### User Settings

### Split editor / window

- What is the proper way to handle vsync ? Respecting the vsync the screen wants, not an arbitrary 60 number
- `CommandContext` grows by one field, one positional `new()` parameter and two threading lines at its construction sites in `editor_state` for every menu or dialog a command can open (`palette`, `nodes_menu_request`, `image_export_dialog`). Group the editor's view state into one struct passed as a single `&mut`?
- how to make sure the runtime rendering doesn't conflict with ui rendering and slow it down ? Especially since they share textures (the UI displays them). (I think the Task System already solved this, at least partially)

### Claude setup

- reorganize structure of the docs folder ?
- are our Gotchas sections really relevant?
- Isn't info too much duplicated between markdown files, doc comments etc? What is the best organization?

### User Documentation

- very important to keep it updated when we change things. And ideally have it nicely integrated inside the software, eg having it contextually when hovering some UI elements or a given node. And also have interactive examples/tutorials directly in the software?

- need its own kinds of tests? Eg asserting that everything has a documentation?

- A shortcuts cheatsheet inside the editor (a Help menu entry, or a command in the palette), listing every keyboard shortcut and canvas gesture. Generated from the keymap and from `egui-noodle`'s `docs/shortcuts.md`, so it can't drift the way a hand-written list in the release notes does (see `2.0.0-alpha.1`'s Highlights in `CHANGELOG.md`)

### Launcher / Auto-updates

-> for later, for now people can buy on steam to get auto-updates
(will become important when we setup the "1€ per month to get updates one month in advance" and will want to release new versions very regularly with nice small updates, fixes, etc)

Also auto-updates? At least for the launcher, maybe we can do it for the Editor for now, bypassing the launcher, as long as we ensure serialization is always compatible, at least during the beta/ptut period

### Web version

- [[Web]]: the [[Player]] runs in a browser, and so will a restricted Editor at launch, for outreach: workshops with nothing to install, trying Coollab from a link, remixable shared projects. Not for beta testers: a native update check or the [[Launcher]] gets them new versions for less, and tests the real product. See `188-Web Editor.md`. Today only web-readiness is enforced (`scripts/check_browser_build.py`). Left to do:
	- The web Player's entry point, and the async GPU work it needs (the `TODO(Web)`s in `runtime`: device creation, error scopes, readback)
	- Make the Editor crate build without `winit` / `egui-winit` outside its platform shell (`main.rs`, `editor_window.rs`), so the rest gets checked for the browser too. `EditorState` no longer needs a window, but still takes a `winit::Window` as the file picker's parent
	- Versioned project files with migrations, rather than forbidding saves on the web
	- WebGPU gaps: no `POLYGON_MODE_LINE` (wireframe renderer), `FLOAT32_FILTERABLE` is optional; `cosmic-text` can't reach system fonts, so bundle them
	- Where a browser build gets the node library and a node's sibling files (`.vs`, IMPORTED images) from: embedded, or fetched

- need to run all the tests (eg UI tests) in Browser too, on top of windows+mac+linux (do we need to test each browser separately ? Chrome+Firefox+Safari at least? Since every other browser reuses the core of one of those three right?)

### Profiling / Benchmark

- The --benchmark of the tests does average all frames of a test into one value, which is good, unless there is big variance. We should measure variance and report each frame separately if the variance is too big
- Setup profiling, get a nice graph of what happens on all threads (notably each render loop thread)
- Profiler that tells the user for each Operation the perf, to help users and devs find problems in their project (ideally also show benchmark result of the UI nodes (aggregate if 1 UI node generated many runtime Operations))
  - The true thing is we should see the generated RtFunction, and then each Op has its profiling info. This is what is truly happening, no weird "mapping 1 or many ops to 1 or many IrNode"
- Tests like at Smode that assert the perfs of something haven't gotten worse? Both for UI and Runtime?

### Tests

- every node that ships with the actual Coollab editor should be snapshot tested to ensure it always renders the same (same code as thumbnails, a modifier gets a standard test image it applies to (might be a different image than from thumbnails: thumbnails want to be aesthetic and showcase the feature properly, tests with simply want to use test pattern? Or maybe its better to use the same rendering as thumbnails exactly, ensuring thumbnails always render the same))

- src/tests is actually just the tests for the runtime / renderer, so maybe it should move inside that crate? The UI tests live inside the editor, etc

- should all of the effects we ship in the editor be snapshot-tested too ? I think so. Don't duplicate them in the tests folder, instead the test app should grab them somehow from the editor folder. Also make sure we don't duplicate too much, keep the complex tests in the test folder only if they were showcasing a bug we fixed, otherwise if it's already in the editor it shouldn't be in tests too. Eg some (all?) of our transitions will be in the editor already so we can remove them from the tests. 

- setup tests for all the new features
  - for audio features, test with 1, 2 or 3 channels per audio data, so we can verify if PerChannel works properly
  - How to test audio input features ? We can at least test input from audio file, and also test volume and fft on fixed audio data. And ideally they output a string into a file, it's easier than to output an image (but NO, it's harder to visually confirm if the output is correct or not)

- Multithread: each test is a task, run on a thread pool => NO, makes it more complicated, risk of tests interfering (eg if a test needs several threads), and risk of bugs. And they mostly are gpu-bound anyways so it probably doesn't save much time?

- "Export as test" command from UI, takes the current scene, saves just the compiler representation of it (nodes, without their position) ("UiGraph").

### No Sleep

eg when exporting video you can turn the screen off but keep computer running
during Play you must keep the screen on

## What does it take to finally make some cool creations? (i.e. what does the PTUT want, but that is not a priority in terms of saving time in the long run)

### Display params of effects in the inspector

- Need to cleanup the Variables system, maybe do the big data model change, pin semantics etc!

### Properly select what is the current output node

### Make a selection of useful ISF effects

- Don't ship full-effect ISFs, just small helper ones like Blur and other post-process effects, and maybe base generators like Noise.

### Let people import their own ISF

- In release  (or should it be a separate flag?) don't hot reload the built in nodes, only the folder with the ones added by the user. Should we include_dir! the built-in nodes to bake them in the exe? If there are many isn't it a problem?

### Reintroduce v1's nodes? Or export scenes from v1 to v2

### Expose 3D nodes

### Expose Text nodes

### Polish the Switcher

- Having the switcher as a node is cool, but we *also* need a dedicated UI really like resolume's grid where all the space is dedicated to laying out all your clips

### Scenes

Maybe a module can also indicate if a param is slow to change at runtime, eg if it can't/doesn't want to keep things loaded all the time. This would say "hey this is a configuration, but please don't play with it at runtime, or at least warn your users they shouldn't do that"

In Coollab, an input port of a scene should be told if what it receives is animated or not, so it can optimize even across function call boundaries.

- save scenes. UI with folders where you can organize your node groups / graphs / scenes, eg having one folder for nice standalone video scenes, one for small helpers, one for each complete VJ show with a switcher setup, one for mapping setup / master scene for a specific venue. Maybe even one for small constants like the wifi address of my leds so I can link it in all projects and change it in one place and everything updates, or my color palette, etc. Are constants just a normal graph with a single node ? I think so, it's cool when we can reuse one familiar concept for many use cases. Also allows to transform it into more than one node, eg if the palette is now stored somewhere in the cloud and I have to do an HTTP request to get it.
  - I can make my small graph setup to output to my led, and use that in master: the graph takes an image, picks a row, and sends that over wifi. No custom Coollab UI / concept, just normal data graph

### Nodes Library / Nodes Menu

- node menu with thumbnails, auto-gen thumbnails for every node, including your custom scene (right-click -> regenerate thumbnail to update it ? Or do we update auto after every save of the scene ? By rendering with the scene with all its params at default value, time at 0 etc)
- Maybe if two UI nodes have the same name+category+etc we just create one node, but it has a dropdown to select between the two actual nodes. This way we could have a Blur node, and if we (or someone else) wants to implement another blur algorithm, it will end up as an option on the usual Blur node. For the users it's nice it means there is a simple concept (Blur), no confusing "Over (light)" and "Over (paint)". And they can switch the "mode" to see what works best for them.

### Improve nodes UX

- Wire snapping affordance: when a dragged wire comes close enough to a pin, a short link grows out of the pin toward the wire, showing what releasing will connect to. Seen in a node program whose name we lost; Node Wrangler's lazy connect is the same idea at node scale. Belongs in [[egui-noodle]] once `pin_at` drives an overlay.
- [[TiXL]] and [[Blender]] have a very good graph UX, take some inspiratoin
- is there still a point in `to_ui_graph` ? now that we own the model, the model could be the ui graph directly, passed to noodle for displaying, and the the compiler for compiling
- nodes minimap, like the nodes lib i used to use in Coollab

## Perform mode / Play mode

- to distinguish "editing a slider in the editor" vs "editing the value during a show, like via midi or osc or timeline or script or trigger etc" maybe we have a Play mode like unity ? This would also prevent people from forgetting to switch to perfmor mode / on-air before a show. This clarifies : you can edit varaibles during a show, and when you stop it everything is back to initial state, ready to be played again from the beginning. The thing to avoid : it's confusing in Unity when you edit something during Play, and then at the end of play you lose your edits. Maybe we have two separate panels: everything changed in the editor, even during play, is persisted, and you have a separate Perform panel whose edits are only for one Play session ?
This also maybe clarifies the question of the VariableRegistry which is both a runtime concept, and also manipulated by the editor. Maybe instead we keep the two worlds separate ? Maybe this even means Editor could be done with web tech, since VaraibleRegistry is purely a Player concern, which can have its ugly debuggin ui in egui. Maybe all the nice editor stuff is done in web, and all the debug tooling and Player UI is done in egui ? BUt probably complicates things, and ideally we wouldstill reuse the same Variable widget (eg slider for float variable), and variable types to edit both in the editor and at runtime. Maybe we even keep a single VariableRegistry, and startng Play just makes a copy of the variable registry so edits done during play don't affect the original in the inspector ?
The Play could start a new window(s) of the Player, so that the editor stays separate, and starts a Player process when it wants to play. This way it is the exact same mode as if the player was started directly from the project, without going through the Editor
Problem : it might be too complex of a system for people who just want to patch and hack around. The unity model is better for big projects, profesionnal users. We would lose the immediacy of "i midi learn this slider, and now i can move it with my controller". Or maybe we keep the "immediate mode", and also have a dedicated Play mode that oopens the proper fullscreen window, so people are still forced to use it, it still properly enables perf optimizations, and doesn'tt persist anything that happens during Play (unless it was edited manually via the editor)

## Engine / Renderer

### Cleanups

- step in end-session-recap : ask if it's worth writing an article about what we just did. Let me judge most of the time, unless you know it's a small cleanup thing.

- rename input_pins as inpin ? and outpin ?

- update the AGENTS.md section about compiler and runtime to talk about the new concepts.
  - Also, early in the documentation we need to explain all our prefixes (Irn, Op, Dty, etc.)*

- To do "variable" override in ISF tests we don't even need Variables, we can just expose those inputs as GraphInputs and let the test framework pass them as args to the RtFunction.
- Variables should be a last-resort thing, high up in the stack to let the UI layer allow the user to control everything via OSC etc. But internally it's much easier to connect pins and pass params to RtFunctions.
- Compiler frontend should basically never use IrnVariable.
- And maybe at the end of IR generation, all unplugged pins are auto-plugged to a Variable ? So that everything the graph doesn't control gets given control to the user ?

- We might still need some ordering between side effects, eg if a node writes a variable and another reads it. Or maybe side effects like writing variables are only done in Sequencer graphs ? Not video scenes ?

- For performance it's important to have lazy resize : eg a LoadImage that we want to render at RenderSize/2 to render in a 4 tile split screen, no need to actually resize image data, the shader of the 4-tile split will naturally do it when sampling the texture. We just need to carry around which resize mode was chosen. It would also allow FlatColor to stay as a 1x1 image, but with a resize mode attached to it telling it to Fill (and when asked about its size it would answer the size port-resize, ie RenderSize).
- Or maybe resizing should be optimized at graph-build time, and runtime doesn't have to worry about it.

### 3D renderer

- need to support various texture format (rgba8, rgba_float32 etc) for hdr textures

- really need to fix caching, copy, mutable data etc. Computer shaders are cheating by owning their "render target"

- **Frame the scene's bounding box by default**, instead of defaulting `orbit` to a radius of 1. Loading a model whose units put it nowhere near that radius currently gives an empty or clipped frame, so every one of the [[3D Renderer]] model tests has to hand-tune an `orbit` in its `config.json5` just to see anything - and the 57 tests in `model_tests/_extras_with_no_refs/` have no tuning, so their committed references are mostly empty frames. Landing this means dropping those per-test `orbit` overrides and regenerating those references.
	- Needs the importer to expose the scene's bounds, which is also what [[Decimate]]-style "the user loaded too big a mesh" heuristics would want.

- the benchmark reveals that rendering is very slow : is it shader creation ? Copying mesh data ? Maybe we were wrong to create one shader per mesh and should instead have a more centralized renderer and every mesh goes through it ? Maybe in release it's much better and were are just seeing slow reflection / compilation in debug mode ? Maybe needs the CSE optimizer ?
  - maybe it to setup proper profiling / benchmarking setup?

### Text

- embed the test font in the repo instead of using a globally installed one
- make a test "text" group
- in text test, don't use var, use constant when possible
- should have both load font and embedded font, and end with a DecodeFont node with bytes coming either from loaded file content or embedded data
- how do we handle locales ?
- have our own default font instead of relying on the cosmic text default (which i think falls back to default system font)
- make the pins Optional for all the small text config like letter  spacing, line height etc
- handle texts that are written top to bottom instead of left to right ? They should overflow when going above a certain height instead of width in the left to right case
- 0 = unbounded => no, make it another option / when the pin is Non it means unbounded
- the unit should not be a separate pin, it should be a new TextSize value type, storing its unit (probably TextSize gets generalized to our single Size type in the future)
- the TextMarkup should be a property associated with the String ? Eg we would have a Text value that knows its markup mode?
- currently PlainTextToReachText applies the same settings (color, size) to the whole text, how do we have different parts of the text having different settings ? Markdown probably does already something like that. Maybe we just concateneta pieces of PlainTextToReachText together ? to create a single text from blocks of text that each have their single setting
- rich char should also be able to configure which font it uses, and then the ShapeText doesn't receive the font system, it's instead a "global" var in the runtime, and each char has a lightweight ref (our Font data type) to the font it wants to use 
- should GenerateFontAtlas be a node ? Or should the atlas just be a hidden global variable that some nodes access internally ?
- currently one char = one cosmic text span, we should benchmark to make sure it's not a perf problem. If it is the ShapeText node should group consecutive chars with the same attributes into a single span
- rename TextGlyph ? It contains its computed position in the layout so it's more than just a glyph ?
- text animations are currently hardcoded ops, we need to be able to express them as a composite node instead : this requires being able to loop over all chars (do we do a Map algorithm ? need to decide how we do loops in coollab), and how to edit on field of the RichChar struct, maybe same compose/decompose that we have for image size, but in this case it's like 8 fields, and if we want to just change translation it's cumbersome to plug all the other pins one to one between the decompose and the compose, being able to make a copy and mutate just the field we want would be nicer, but reasks the mutability question. Or maybe we do something similar to the rust ..Defualt::default() syntax where all unspecified fields take the field from the otehr value. IN graph syntax: a node that takes a RichChar, and has optional pins for all the fields, and if you set one pin it overrides the value in the input RichChar. But it's not enough for our case, we want to know the initial translation and modify it, not just blindly overwrite it. Maybe we have optinoal subgraphs for each field that epxlains how to modify it ? Or maybe we just keep the pin override, and plug into it : the same initial RichChar->ExtractTranslationComponent->Translate ? 
- the markdown parser is missing headings syntax, strikethough, etc ? maybe bots of html? 
- check the ref images to make sure the features behave as we expect
- can some tests be grouped as variants of a single test? Eg all the alignment ones?

### Pin semantic

- PB: when creating a node group that eg represents a 3D scenes, users want to manipulate its output as a single Model pin, not separate vertex and index buffers etc. So, maybe not in the IR graph, but at least in the data graph, or even one lever higher, we need to have more complex pins to store eg a full 3D scene. => probably the Table solve this

- In ISF the frontend still registers as variables: Time/FrameIndex/VideoTime, which the runtime mutates per frame via for_each_mut.
=> indicates we really need pin semantics. Typically if a switcher wants to control the time of each scene, it probably wants each scene to be a RtFunction that takes Time/FrameIndex/DeltaTime as a runtime parameter. ISF must let us control how their time is driven. Samee as for rendersize, grabbing it from a global variable is bad, removes control from the caller
=> and what the fuck is VideoTime?
- FrameIndex, date, time, delta time should probably not be blackboard variables. FrameIndex for sure shouldn't be. The only tricky thing is how do we feed time / frameindex ? Global ? But a switcher probably wants to reset them when switching scene. (Deliberately *not* snapshot-tested: whether resetting is the right default - or whether there should be several behaviours to pick from - is undecided, and a reference image would pin a decision we expect to move. See [[Image Switcher (Launchpad Node)]])

- maybe we should build the ir graph UI first and then we will see how much we need pin semantic or not to autoplug stuff like render size from the user pov

- Auto-forward Ambient pins ? Eg if the subgraph  of a PerChannel needs Time, but the PerChannel doesn't provide it, it gets auto-plugged to the Time input pin of the parent graph ? Or automatically creates a Time pin on the PerChannel node?
- Maybe it's good to distinguish Ambient (autofilled) pins and Role pins (do we want Role pins ? Or a Node Signature ?)

- should FrameIndex be a separate data type (annoying because it forces a conversion FrameIndex->int when passing to shader UBO), or is the semantic annotation on an int enough ? Maybe our data types shouldn't carry semantic, because it will make the irgraph cumbersome, too many conversions needed etc. Semantic might be all we need for editing / checking eg finding the RenderSize pin to plug it automatically. And then irgraph stays low-level and close to the metal, we only create a new data type if there is something genuinely different to carry (eg Time needs its unit (second /Millisecond), it can't just be Float) Maybe even VertexBuffer and IndexBuffer types were not a good idea to introduce ? They are just generic wgpu Buffers. And then the semantic helps makes the distinction, and type check that you don't plug a vertex buffer into an index buffer ? Maybe ImageSize too doesn't earn it's weight (though technically it rejects an x or y of 0, unlike IVec2 - and `Uint`/`UVec2` no longer exist at all, see [[Variable]])
  - if we do that we can probably remove the need for `connect_uniforms()` to auto-insert conversions when necessary, which i don't quite like because it hides things away from the shadertoy frontend function for example, nodes get auto-inserted without you realizing
  - **Is IRGraph really the place to have semantic though ? Maybe for RenderSize, but for the transition inputs (from_image, to_image, transition_percentage) maybe not ? Yet irgraph is what we will pass around : a Switcher will need to hold a Transition irnode, and pass the right arguments to each pin** (EDIT: now that we have DataGraph/Node, maybe the semantic only lives there and not on the IrGraph, which makes it more okay ?)

- the shadertoy/isf always returns a node with one image output pin, so we should have something in the rust type system to indicate that. Eg maybe a IrGeneratorNode type ? So that eg the Switcher instead of storing any nodes stores an actual IrGeneratorNode ? And also difference test wouldn't have to do the runtime-checked `try_connect(moving_disk)` if we knew moving_disk as a single output pin of Image (the check would move to compile time)

- maybe RenderSize just become one normal input of the graph, in case you want your graph to produce images. This makes non-image graphs (eg one that just outputs a string) not having to be coupled with that RenderSize concept. It's very good that RenderSize is a pin because we might want to render a specific subgraph at half resolution, so it's good that it's not reading from a global RenderSize variable, but instead has an explicit input.
  - The auto-resize to render size at the end of the RtFunction that the runtime currently does probably disappear ? It's the responsibility of the IrnGraph to do that. And for example some graphs that are just ()->Image can't have their render size controlled (eg just a LoadImage node). (We should add warning if an input pin is unused, to avoid people forgetting to use their RenderSize input) This avoids putting a resize if the graph can already prove that it's output is at the right size. But adds the risk of forgetting to resize at the end of the graph if necessary. But that also removes the weird thing were the runtime injects a resize that you have no control over (Fit and Placement modes)
  - Nodes like a gen ai that always renders at 500x500 would not have a RenderSize pin. If we want to control RenderSize we would have to explicitly place a Resize node. Some .mod too would not necessarily be able to respect the RenderSize
  - A node that splits the screen in 4 and renders 4 different scenes in each corner, can tell each scene to render at half resolution.
- Probably Time and FrameIndex (and CurrentDate) too become explicit pins on the Node, this way we can choose how we control them (eg a Switcher can decide to have one FrameIndex per scene, or not, and reset it by itself when switching scene). This pushes towards a Pin Semantic rather than one global Node Signature. Since eg the snapshot tests when something that take a RenderSize and outputs an Image, but then if there is a Time pin we will provide the necessary info, same for FrameIndex, CurrentDate etc. And some nodes will not have those pins if they don't need that info, and then we can still use them. So the Snapshot Test will need to iterate over all the pins with semantics, and provide each of them if they are requested. This is a much nicer design than global Variables.
- Some pin need fixed semantics (maybe better than the primary vs secondary distinction ?) Eg RenderSize is a semantic. The current image producing nodes that the runtime expects would be of the shape RenderSize->Image. And the new string snapshot tests would be of the shape ()->String.
  - That same pin semantic can be reused to defined the old "ModuleSignature", eg a node with pins Image1, Image2 and TransitionPercentage is a transition. Maybe it's better to have semantic on each pin, rather than a global "here is the signature of this node" ? Or maybe not
- Replace the graph's input pins with DtnGraphInputs and DtnGraphOutputs (a single node stores all the inputs / outputs, so that we can choose the order of inputs / outputs explicitly) NB : that's a node with multiple outputs ! But since it does disappear during codegen it will not cause problem with runtime caching

### Runtime

- The OpKind CPU/GPU is a bad system that doesn't really work. Need to find a better way to only flush gpu command encoder when needed. (cf for example the TODO(OpKind) in op_image_size.rs)
- Need a much smarter caching strategy, don't cache every node, only cache those that matter, and that are at the end of a dependency chain, and that don't rerender every frame anyways
  - we should know if a Function is pure or not (is it possible to cache or not), and if it wants/needs to be cached (is it slow to compute?)
  - [[Change-Group Caching]]: skip provably-dead attachment copies (LoadOp::Clear / runtime copy-on-write), and skip caching for cheap ops

- Outputting to different screens / LED can also exposed as an IrGraph ? How do we handle different framerates ? (Maybe just we update at the rate of the fastest, and each screen always outputs the latest image, this way each output never has more than 1 frame of delay in worst case)

### Compiler backend

- code-review lower.rs
- Need to analyze the whole design of the backend / lowering and improve things, remove boilerplate, reduce chances for making programming errors

### Test IrGraph features, introduce loops

- i think a loop is gonna be an Ir node that takes a subgraph for the body, and a subgraph for the continuation condition (tricky the continuation condition might want state (the index of a for loop) or access to various external info (the size of a given image in JFA)). Or maybe we don't do imperative loops, just map, filter, reduce etc ? And how does it work when JFA wants to keep passing the same image into the loop and mutate it each iteration ?

- Next step : build features that exercise the new compiler and runtime structure : not features that simply need a new Operation, but features that are purely on the compiler side and then get lowered to a LlGraph with a few ops:
  - JumpFloodingAlgorithm is a great use case. A few tricky things:
    - The number of render passes we need to do depends on the size of the texture: this will probably require introducing the notion of Loop into the OpList / IrGraph
    - The output of JFA is a Texture, but a Texture that contains an SDF, not normal color data. How and at which level (compiler, runtime, ... ?) do we handle that, how to "convert" so that the next effect which wants an SDF as input knows to use that texture, just as it could use a hardcoded wgpu string defining the sdf function.
      - This also starts to beg the question of generating shader code from the UiGraph, so we are connecting with what Coollab v1 did and maybe start bridging that gap
  - Bloom is a great use case too : just spawn a few ImageDownscale ops (in a loop, with a dynamic amount of iterations) Probably simpler than JFA as it does not introduce the notion of SDF, just the notion of Loop
- all our small logic and arithmetic ops (eg taking render size and dividing it by two, or looping until a texture size is 1, etc) should they be expressed via a scripting language ? Probably not we don't want to spawn a Lua interpreter if we know at compile time that we just want to divide a number by 2 (Script are great for custom user-defined complex number processing pipelines). So we probably need an efficient way to represent them for the runtime. The are kind of ops, but still quite different from the current ones : no heavy calculation, no need for caching, they just output one number / bool, not a full image or buffer. In some sense they are similar to the ValueSources : they produce a Value that doesn't need caching. Maybe we should revisit our design and have ValueSources be normal ops that put a value into a register. Some ops need caching, others don't and that's okay maybe ? Also : is a register really a nice perf gain ? or simplicity gain ? Maybe we can use another concept. Anyways, we need a way to express compute the bool "is image.width > 1" and then pass that bool as a loop condition / jump statement condition. Or maybe we need a completely other level than the OpList ? Maybe these two concepts do not mix well together ? (big computation intensive ops, and small computation ops) Though it would be nice to unify them.
- Bokeh blur

### Debug UI for IrGraph

- start by a UI for the IrGraph, where we can see caching, what is rendering and what is not, each frame. Also preview thumbnail the output of each node (texture, or number, or buffer)
  - Also allow to create/edit IrGraphs from that UI

## Cool effects

- Very efficient blur: https://youtu.be/YJVYX8tllj4

## Communication

- décider d'une plateforme de crowdfunding (OpenCollective ? Patreon ? les deux ? une autre ?). Aussi quelle est la meilleure stratégie crowdfunding ? Donner accès aux versions beta ? Meetup avec dev, pouvoir donner feedback et idées, etc ? Ptet tous les articles sont toujours publis (cross-postés sur le blog) et comme ça ils teasent les features, et ça c'est pour les patreon uniquement l'early-access
- consider Product Hunt, cf PixieEditor https://www.producthunt.com/products/pixieditor?utm_source=other&utm_medium=social
- create the Steam page
  - **Steam** - a store page (Krita-style: free, optional paid). Worth it for distribution + wishlists, but it's a real commitment (Steamworks onboarding, the $100 fee, store assets). Create it when we're ready to sell/distribute, then announce via its dashboard (no API).
  - **Product Hunt** - a one-off launch day (cf. PixiEditor). Pick the date deliberately, prep the gallery + maker comment (`/cross-post` produces `product-hunt.txt`). Fully manual.
  - When either goes live, add it via `/update-link` and flip its row in `brand/links.md` from *planned* to live.

- Announce Beta + "corwdfunding strategy": 
  - I release the first beta for everyone once it is ready, and then for updates they land with 1 month delay free and open source. Basically I have two version of the code: the one I am working one, and that patreons get access, and then after 1 month each bit of code moves into the public version of the code. This allows me to keep the project fully free and open-source, while still giving some perks to the people who help me support the project. The money is not meant to become my salary, this would require too many people to donate and I don't necessarily expect that to happen any time soon. But it allows me to make cool stuff happen, like an in-person meeting / party, or paying the trip for interns to go some cool places like conferences, festivals to play their creation etc. First goal might be to help pay the trip to Lille for the ptut. I can ask them to ask around them for people to donate, all the Imacs etc. And we can make cool insta stories showing what we have been able to do with the money people gave us! And pitch the next monetary goal, like in-person meeting / party that would be so amazing. It's cool if people can see goals: what their money will be used for, we can eg give an estimate of how much it would cost for a trip for 4 persons in Lille.

## Pull Request / publish

- publish ISF extension
  - add ISF icon to vscode extension once vidvox answers
  - Make a publisher account at marketplace.visualstudio.com with the coollab publisher name
  - add this extension to recommended extensions for the repo
- PR egui: the documentation of "add_visible_ui" says "greyed out and non-interactive
- PR to naga for all our branches (check if there are existing issue / PR related to this) => code review: apply all good practices, check how it's done elsewhere in the codebase, when linkinh to the spec give a link to the exact part
    > Hi! Here is a PR for naga! I'm starting with small ones but I would really like to get involved into improving the GLSL frontend as I need it for a personal project. So any advice / good practices are welcome as I learn the codebase and get ready to tackle bigger PRs! (I'm creating a VJ app where you can import ISF shaders, so I need to make sure that we support any random glsl shader found on the Internet)
- publish our DATE ISF shader on the online ISF browsing site

##

- support running debug exe outside of the ide (node path problems)
- investigate quality of hash used when choosing var id (important, saved in project file)
- sometimes we use version(), sometimes we use hash, maybe always using hash is better? But how to handle "always changes"? (nb: that always/never/maybe enum is annoying because we often have to convert it to a single version number)
- 14573 760
Build a nice resolution picker, with presets and ability to save your own, and ability to scale (eg use 1080p, but then halve resolution)

##

- make a crate with all our wrapper ui on top of egui, so we can reuse it in all gui apps (test app? player?)
- Coollab on Raspberry Pi !
  - [This model is the cheapest](https://raspberrypi.dk/en/product/raspberry-pi-5-1gb/), just need to check if 1GB of Ram is enough to run Coollab (especially when loading some images, and doing some python cpu stuff (can we run python on raspberry ? Or do we stay limited to Lua ?)) NB: all Raspberry 5 have the same GPU
  - Dow e need to make a build of Coollab for RaspberryPi ? Or can it run the standard linux exe ? (appimage/flatpack?). Maybe we do a WASM/WASI build of Coollab to support all platforms that we don't provide native builds for directly ? => Yes it's standard linux, but ARM architecture (not x86 like most PCs) maybe we need a special build for that ?
- Output cleanup:
  - remove or fix Screen mode
  - configure color space
- Midi cleanup:
  - reintroduce "emulate midi controller"
- Save cleanup
  - [ ] Save / Load several projects
  - [ ] save ndi path (as a user setting, not project setting)
- faire la vue où on peut voir toutes les variables, avec les trois onglets "Custom", "Core" et "Parameters" (pas sûr du nom du dernier)
  - Ptet les variables en plus du nom et de l'id ont une source" qui dit de quel node / scène ça vient, mais ptet trop compliqué à maintenir
  - Pour auto-enlever les variables, les ISF / nodes qui créent des variables devraient stocker un object dont le destructeur remove les variables
  - Description des trois catégories (à mettre dans l'UI):
    - "Custom": créé par les utilisateurs, via l'UI ou via OSC / HTTP / MIDI etc (pour Midi c'est ptet mieux de créer une variable normale, et ensuite la mapper sur du MIDI. L'autre alternative c'est dès qu'on envoie du MIDI, ça crée une variable correspondante, et ensuite le user peut la renommer, changer la range etc)
    - "Core": var de Coollab, toujours là (Caméra, Time, Time Speed)
    - "Parameters": params created by all the effects / nodes etc. Will get removed when the effect gets removed, don't depend on them, don't expect them to be always there (probably the get variable node only allows to use Custom and Core variables (or at shows a warning when trying to use a Parameter))
  - Maybe the categories are not just defined by a namespace in the name ("/Core/time"), but by an internal enum set by the Rust code, so that if users create a "/Parameter/bob" variable it will end up in Custom like the others and not in Parameters
- integrating texture in UI: dpi : re-check when changing monitor
- no need for OutputNodeId. The last node of the graph in topological order is implicitly the output one

- cleanup ISF download code:
  - how easy would it be to create the same UI in Dioxus?
  - button "Add to collection" with a tooltip saying it copies file locally
  - make isf module private again ? And expose something at the compiler level to load isf?
  - remove fallback_image_path
- export Coollab 1.x to ISF (could even do multiple ISF in a row if we have a Caching node)
- hot reloading of images (make a note for later to disable in Perform mode? but some funny setups might depend on that (e.g. another system modifies the image on disk and the user expects it to reload) Its probably fine to always be hot-reloading (but keep a note of that design decision))
- For post-process switcher, the sub-graphs need the input image? We probably need a new texture source with the ID of the "pin" inside the switcher, or maybe we point them directly to the right Operation in the parent graph at compile time.
- How do we share the command encoder between the parent and child graph?
- Maybe the pull model was better instead of topo sort? There was no need to struggle with a special case for subgraphs (but maybe multithreaded CPU nodes would become a problem?) Can we even go back to a pull model now with the current architecture? Or is topo sort way too useful for all things we have done?
- an Operation could output several textures (e.g. a 3D Render has both color and depth). Maybe for now we just create a dedicated Data type? I don't think we would have a node creating two color textures, especially since they are supposed to be quite atomic

##

- [[ISF]]
	- publish ISF extension
		- add ISF icon to vscode extension once vidvox answers
		- make a publisher account at marketplace.visualstudio.com with the coollab publisher name
		- add this extension to recommended extensions for the repo
	- publish our DATE ISF shader on the online ISF browsing site
	- cleanup ISF download code
		- how easy would it be to create the same UI in Dioxus?
		- button "Add to collection" with a tooltip saying it copies file locally
		- make isf module private again? And expose something at the compiler level to load isf?
		- remove `fallback_image_path`
- Layering effects on each other inside a switcher scene - the [[Layer]] stack, which is the half of the switcher work still open.
- [[Image Switcher (Launchpad Node)]]. The plan is to test that feature, which is the big highlight of 2.0, and be able to demo it to people quickly during the [[Crowdfunding]]. And then the rest of the compiler will be built later, but for now with [[ISF]] we already have enough generators and modifiers and transitions.
	- How do we share the command encoder between the parent and child graph?
	- Maybe the pull model was better instead of topo sort? There was no need to struggle with a special case for subgraphs (but maybe multithreaded CPU nodes would become a problem?) Can we even go back to a pull model now with the current architecture? Or is topo sort way too useful for all things we have done?
- Coollab 1.x Export to ISF — could even do multiple ISF in a row if we have a Caching node. See [[Export ISF from v1]] for the v1→v2 specifics
- [[Serialization]]
- Background for all web panes, and default preview to a black texture instead of transparent when we haven't rendered anything yet
- [[Scene]]
- [[Mapping]]
- Output to wifi (LED)
- Color Ramp
	- Color Spaces
		- I need to learn more about HDR. Are there things I need to think about now to prepare support in the future?
		- And learn about OCIO
	- Auto blend modes / Color transitions based on Color Spaces
	- Dropdown to automatically use any scene / node compatible with "Color transition" signature
	- On node, add a pin for each marker to control them via the graph
- Webcam (to serve as an `inputImage` for ISF)
- Bloom (find an ISF that does that?)
- Regarder plein de tutos Touch et voir si on peut les faire dans Coollab 2.0
- Try Bevy again, with the Output Manager asking it to render from time to time. The Output Manager controls all the windows / spout and the event loop, and drives the Runtime. Or I could use separate libs for text rendering, pbr rendering, etc.
- Variables Store
	- Don't put a big mutex on the whole state, put mutexes on individual variables of the struct
	- investigate quality of hash used when choosing var id (important, saved in project file)
	- sometimes we use `version()`, sometimes we use hash — maybe always using hash is better? But how to handle "always changes"? (NB: that always/never/maybe enum is annoying because we often have to convert it to a single version number)
	- faire la vue où on peut voir toutes les variables, avec les trois onglets "Custom", "Core" et "Parameters" (pas sûr du nom du dernier)
		- ptet les variables en plus du nom et de l'id ont une "source" qui dit de quel node / scène ça vient, mais ptet trop compliqué à maintenir
		- pour auto-enlever les variables, les ISF / nodes qui créent des variables devraient stocker un object dont le destructeur remove les variables
		- description des trois catégories (à mettre dans l'UI):
			- "Custom": créés par les utilisateurs, via l'UI ou via OSC / HTTP / MIDI etc. (pour MIDI c'est ptet mieux de créer une variable normale, et ensuite la mapper sur du MIDI. L'autre alternative c'est dès qu'on envoie du MIDI, ça crée une variable correspondante, et ensuite le user peut la renommer, changer la range etc.)
			- "Core": var de Coollab, toujours là (Caméra, Time, Time Speed)
			- "Parameters": params created by all the effects / nodes etc. Will get removed when the effect gets removed. Don't depend on them, don't expect them to be always there (probably the get variable node only allows to use Custom and Core variables, or at least shows a warning when trying to use a Parameter)
		- Maybe the categories are not just defined by a namespace in the name ("/Core/time"), but by an internal enum set by the Rust code, so that if users create a "/Parameter/bob" variable it will end up in Custom like the others and not in Parameters
- Output Config UI?
- Spout? NDI?
- Simulation nodes
- Teaser: letters falling one by one, that spawn a cloud of dust / fluid sim when they fall

## Flow graph (sequencer)

- I like the name: Flow graph for control flow, logic, events over time, and Data graph for "stateless", "pure", functional, declarative, given some inputs produce an output *immediately*
- Outputting to a screen at a given FPS can be a Flow graph?
  - Flow graphs should kinda mix with data graphs, namely they should accept normal Data pins on top of their dedicated Control Flow pins, and so you could have Data nodes in a Flow graph.