## Tests

- to test some irnodes that don't output an image, maybe they can output text into a text file and we snapshot that ? Would be great.

- setup tests for all the new features
- How to test audio input features ? We can at least test input from audio file, and also test volume and fft on fixed audio data. And ideally they output a string into a file, it's easier than to output an image (but NO, it's harder to visually confirm if the output is correct or not)
- Multithread: each test is a task, run on a thread pool

- "Export as test" command from UI, takes the current scene, saves just the compiler representation of it (nodes, without their position) ("UiGraph").

## IrGraph

### Cleanups

- should irn_vertex_buffer_layout really exist ? Since it disappears during lowering and doesn't correspond to an op, and is pure config we never want to change.

- should we really have many differnet int data types ? (int and uint, maybe also 32 vs 64 bit ?) Or just a single Int type (maybe 64 bit to be safe ?), and convert internally where necessary eg feeding a uint in a ubo. I like single int type, avoids having conversions eveywhere when differnet nodes use different types. But maybe i'm going down the road of scripting languages like javascript, which will be annoying in the future ? (but at least we keep distinction between int and float which is important !) Also maybe use 64 bit float only ?

- Make a helper in the compiler-frontend to create a render pass : we just pass two string for vertex and fragment shader, and it creates the string constant nodes, going into shader nodes, going into pipeline node. Could also handle creation of bind groups ? Will be very useful because we will very often create shaders with compile-time known strings (eg for 3D rendering)

- only pass texture size if the ISF shader actually needs it?

- Dedicated pass to rename the [[IrGraph and OpList|IR]] pin types under the naming convention (guidelines `1-ir-architecture.md` "IR type naming"; rationale in post-mortem `116-Ir Prefix and Pin Type Naming.md`). Only the safe bind-group renames landed with it; the pin churn was deferred because it's pervasive (spans runtime + compiler-backend and many call sites) and deserves its own reviewable pass.
	- Three confusingly-similar "output" concepts need distinct names: `OutputPin<T>` (typed output handle, likely keep), `IrPinRef` (untyped producer address `{node, output}` — it's an address, not a pin; `IrOutputRef` is the honest direction, NOT `IrOutputPin`), and `IrOutputPin` (the output descriptor: name + DataType)
	- Resolve the `IrInputPin<T>` (prefixed) vs bare `OutputPin<T>` asymmetry
	- Mind the lowered `OutputPinRef` (enum Operation/Source) so new names don't collide
	- Apply the convention: drop `Ir` from data/support types, bare when unique, `ir::`-qualified when overloaded
	- Do NOT eliminate type erasure — `IrPinRef` (traversal-layer address) and `ErasedValuePin`/`BoundaryPort` (dynamically-typed) are load-bearing => NO, see PM 116

- How to do "multipin" eg a Mesh can take any number of VertexBuffer as input. Do we do a vec<VertexBufferPin>, or a multipin<VertexBuffer>, or a pin<list<vertexbuffer>> ? IrnUniformBuffer has the same problem (and also it can have any type of pins, not just one fixed vertexbuffer type). (The "who names the pins" concern is solved: the node's `add_*`/`entry` methods stamp the metadata, callers only pass producers - see guidelines `1-ir-architecture.md` and `130-Node Construction API.md`.)
  - Also need to fix : IrnRenderPipeline lost its #[derive(IrInputPins)] sub-struct (callers now write pipeline.vertex_shader.connect(...) instead of pipeline.input_pins.vertex_shader...) — the dynamic layout pins force a hand-written IrNodeView anyway, and the derive can't mix fixed + dynamic pins.

- the ISF tests, if the isf is a transition should setup a special test that outputs several frames, between two given images (the isf test image and the test pattern?). We can do that detection automatically based on the pins semantics
- When creating eg the irgraph for ISF, should we really ever create Variables? Instead we should have many pins for each input (image or simple value), pins carry their metadata, and then depending on context we choose how to plug them : tests can use constants set at the default value of the metadata (or variables if overriden in the json)
- When creating eg the irgraph for ISF, should we really ever create Variables? Instead we should have many pins for each input (image or simple value), pins carry their metadata, and then depending on context we choose how to plug them : tests can use constants set at the default value of the metadata (or variables if overriden in the json, or just pass them as arguments to the RtFunction)
- rename input_pins as inpin ? and outpin ?
- rename IrGraphTests to IrTests + update documentation (needs to produce an Ir, does not necessarily have to go though IrnGraph)
- maybe IrTests actually return the Function rather than the IR ? (but how about the declaration of variables that need to be added to the blackboard? Maybe a type that holds the function + list of variables ?)

- rename OpSequence to Function (or RtFunction? to make the distinction with Ir stuff which are pure description / source code) (or what is the compiled-side name for a function ? Because a function is usually the source code thing, but i think it's also the name of the actual thing in the assembly) (or ExecutableFunction, but too verbose ? more confusing than clarifying ? but that's what it is : an actual concrete object you can execute, with inputs and outputs) : this is what a IrNode compiles down to : an executable function, that has inputs and outputs. Each snapshot test produces an IrNode (either RenderSize->Image or ()->String), which then gets compiled to a function, then we execute that function with the right parameters
- we should know if a Function is pure or not (is it possible to cache or not), and if it wants/needs to be cached (is it slow to compute?)
- [[Change-Group Caching]]: skip provably-dead attachment copies (LoadOp::Clear / runtime copy-on-write), and skip caching for cheap ops

- ConstantSource is awkward. Isn't IrnConstant enough ? If we really need the type-erased version, at least don't call it ConstantSource, call it something more similar to IrnConstant

- on the IrNodes / Operations everything should be a pin ! Evertyhing should be configurable by the frontend. Make it an IMPORTANT guideline

- FrameIndex, date, time, delta time should probably not be blackboard variables. FrameIndex for sure shouldn't be. The only tricky thing is how do we feed time / frameindex ? Global ? But a switcher probably wants to reset them when switching scene. (Need to do an irgraph test to enforce the behaviour of resetting time or not. Can have two subscenes that just do an OpFlatColor (one red, one green, and add the two channels))

- would be nice, when the enum comes from the rust enum, that the data type indicates it instead of just saying Enum:
pub placement: IrInputPin<dtype::Enum>,
pub filter: IrInputPin<dtype::Enum>,
  - Also the resolve_enum function currently takes a describe_pin function, which seems overkill / ugly. Maybe having the enum properly typed fixes this ?
- Crate rename runtime_desc → operation_desc
- rename OpLoadImageDesc -> OpDesc_LoadImage
- rename OpSequence -> Executable / ByteCode ?
- Code review the resize_image test
- One /split candidate to consider after you commit: runtime/src/graph/gpu_context.rs grew to hold SharedContext + GpuContext + TextureContext + OpInputs + the pin resolvers — splitting the resolvers out could help, though it's cohesive as-is.

- during lowering do some checks to ensure the vertex buffer matches the vertex buffer layout

- todo: internal warning if the preload of an image fails (eg because the variable can't be found yet. This shouldn't happen ideally)

- update the AGENTS.md section about compiler and runtime to talk about the new concepts.
  - Also, early in the documentation we need to explain all our prefixes (Irn, Op, Dty, etc.)

### Multipin

- Also need to fix : IrnRenderPipeline lost its #[derive(IrInputPins)] sub-struct (callers now write pipeline.vertex_shader.connect(...) instead of pipeline.input_pins.vertex_shader...) — the dynamic layout pins force a hand-written IrNodeView anyway, and the derive can't mix fixed + dynamic pins.

### Pin semantic

- maybe we should build the ir graph UI first and then we will see how much we need pin semantic or not to autoplug stuff like render size from the user pov

- Auto-forward Ambient pins ? Eg if the subgraph  of a PerChannel needs Time, but the PerChannel doesn't provide it, it gets auto-plugged to the Time input pin of the parent graph ? Or automatically creates a Time pin on the PerChannel node?
- Maybe it's good to distinguish Ambient (autofilled) pins and Role pins (do we want Role pins ? Or a Node Signature ?)

- Write that guideline somewhere : IR = very close to metal, for example we don't add a Mesh data abstraction in there, because it doesn't correspond to any wgpu object. The true types are vertex buffer and index buffer, and in the frontend we might group them in a Mesh struct, but in the IR they are separate things, that happen to all get plugged together in the same RenderPass (or maybe not, eg the Shadow Map render pass only needs the POsition vertex buffer, not the UV/normal vertex buffer. That's why it's good to not have them grouped: in the IR we only plug what is necessary)

- should FrameIndex be a separate data type (annoying because it forces a conversion FrameIndex->int when passing to shader UBO), or is the semantic annotation on an int enough ? Maybe our data types shouldn't carry semantic, because it will make the irgraph cumbersome, too many conversions needed etc. Semantic might be all we need for editing / checking eg finding the RenderSize pin to plug it automatically. And then irgraph stays low-level and close to the metal, we only create a new data type if there is something genuinely different to carry (eg Time needs its unit (second /Millisecond), it can't just be Float) Maybe even VertexBuffer and IndexBuffer types were not a good idea to introduce ? They are just generic wgpu Buffers. And then the semantic helps makes the distinction, and type check that you don't plug a vertex buffer into an index buffer ? Maybe ImageSize too doesn't earn it's weight (though technically it rejects an x or y of 0, unlike UVec2)
  - if we do that we can probably remove the need for `connect_uniforms()` to auto-insert conversions when necessary, which i don't quite like because it hides things away from the shadertoy frontend function for example, nodes get auto-inserted without you realizing
  - **Is IRGraph really the place to have semantic though ? Maybe for RenderSize, but for the transition inputs (from_image, to_image, transition_percentage) maybe not ? Yet irgraph is what we will pass around : a Switcher will need to hold a Transition irnode, and pass the right arguments to each pin**

- the shadertoy/isf always returns a node with one image output pin, so we should have something in the rust type system to indicate that. Eg maybe a IrGeneratorNode type ? So that eg the Switcher instead of storing any nodes stores an actual IrGeneratorNode ? And also difference test wouldn't have to do the runtime-checked `try_connect(moving_disk)` if we knew moving_disk as a single output pin of Image (the check would move to compile time)

- FrameIndex, date, time, delta time should probably not be blackboard variables. FrameIndex for sure shouldn't be. The only tricky thing is how do we feed time / frameindex ? Global ? But a switcher probably wants to reset them when switching scene. (Need to do an irgraph test to enforce the behaviour of resetting time or not. Can have two subscenes that just do an OpFlatColor (one red, one green, and add the two channels))

- maybe RenderSize just become one normal input of the graph, in case you want your graph to produce images. This makes non-image graphs (eg one that just outputs a string) not having to be coupled with that RenderSize concept. It's very good that RenderSize is a pin because we might want to render a specific subgraph at half resolution, so it's good that it's not reading from a global RenderSize variable, but instead has an explicit input.
  - The auto-resize to render size at the end of the OpSequence that the runtime currently does probably disappear ? It's the responsibility of the IrnGraph to do that. And for example some graphs that are just ()->Image can't have their render size controlled (eg just a LoadImage node). (We should add warning if an input pin is unused, to avoid people forgetting to use their RenderSize input) This avoids putting a resize if the graph can already prove that it's output is at the right size. But adds the risk of forgetting to resize at the end of the graph if necessary. But that also removes the weird thing were the runtime injects a resize that you have no control over (Fit and Placement modes)
  - Nodes like a gen ai that always renders at 500x500 would not have a RenderSize pin. If we want to control RenderSize we would have to explicitly place a Resize node. Some .mod too would not necessarily be able to respect the RenderSize
  - A node that splits the screen in 4 and renders 4 different scenes in each corner, can tell each scene to render at half resolution.
- Probably Time and FrameIndex (and CurrentDate) too become explicit pins on the Node, this way we can choose how we control them (eg a Switcher can decide to have one FrameIndex per scene, or not, and reset it by itself when switching scene). This pushes towards a Pin Semantic rather than one global Node Signature. Since eg the snapshot tests when something that take a RenderSize and outputs an Image, but then if there is a Time pin we will provide the necessary info, same for FrameIndex, CurrentDate etc. And some nodes will not have those pins if they don't need that info, and then we can still use them. So the Snapshot Test will need to iterate over all the pins with semantics, and provide each of them if they are requested. This is a much nicer design than global Variables.
- Some pin need fixed semantics (maybe better than the primary vs secondary distinction ?) Eg RenderSize is a semantic. The current image producing nodes that the runtime expects would be of the shape RenderSize->Image. And the new string snapshot tests would be of the shape ()->String.
  - That same pin semantic can be reused to defined the old "ModuleSignature", eg a node with pins Image1, Image2 and TransitionPercentage is a transition. Maybe it's better to have semantic on each pin, rather than a global "here is the signature of this node" ? Or maybe not
- Replace the graph's boundary-input pins with IrnGraphInputs and IrnGraphOutputs (a single node stores all the inputs / outputs, so that we can choose the order of inputs / outputs explicitly) NB : that's a node with multiple outputs ! But since it does disappear during lowering it will not cause problem with runtime caching

- the ISF tests, if the isf is a transition should setup a special test that outputs several frames, between two given images (the isf test image and the test pattern?). We can do that detection automatically based on the pins semantics

### Test IrGraph features, introduce loops

- Next step : build features that exercise the new compiler and runtime structure : not features that simply need a new Operation, but features that are purely on the compiler side and then get lowered to a LlGraph with a few ops:
  - JumpFloodingAlgorithm is a great use case. A few tricky things:
    - The number of render passes we need to do depends on the size of the texture: this will probably require introducing the notion of Loop into the OpList / IrGraph
    - The output of JFA is a Texture, but a Texture that contains an SDF, not normal color data. How and at which level (compiler, runtime, ... ?) do we handle that, how to "convert" so that the next effect which wants an SDF as input knows to use that texture, just as it could use a hardcoded wgpu string defining the sdf function.
      - This also starts to beg the question of generating shader code from the UiGraph, so we are connecting with what Coollab v1 did and maybe start bridging that gap
  - Bloom is a great use case too : just spawn a few ImageDownscale ops (in a loop, with a dynamic amount of iterations) Probably simpler than JFA as it does not introduce the notion of SDF, just the notion of Loop
- all our small logic and arithmetic ops (eg taking render size and dividing it by two, or looping until a texture size is 1, etc) should they be expressed via a scripting language ? Probably not we don't want to spawn a Lua interpreter if we know at compile time that we just want to divide a number by 2 (Script are great for custom user-defined complex number processing pipelines). So we probably need an efficient way to represent them for the runtime. The are kind of ops, but still quite different from the current ones : no heavy calculation, no need for caching, they just output one number / bool, not a full image or buffer. In some sense they are similar to the ValueSources : they produce a Value that doesn't need caching. Maybe we should revisit our design and have ValueSources be normal ops that put a value into a register. Some ops need caching, others don't and that's okay maybe ? Also : is a register really a nice perf gain ? or simplicity gain ? Maybe we can use another concept. Anyways, we need a way to express compute the bool "is image.width > 1" and then pass that bool as a loop condition / jump statement condition. Or maybe we need a completely other level than the OpList ? Maybe these two concepts do not mix well together ? (big computation intensive ops, and small computation ops) Though it would be nice to unify them.
- Bokeh blur

### UI for IrGraph

- start by a UI for the IrGraph, where we can see caching, what is rendering and what is not, each frame. Also view the output of each node (texture, or number, or buffer)
  - Also allow to create/edit IrGraphs from that UI

## Compiler backend

- code-review lower.rs
- Need to analyze the whole design of the backend / lowering and improve things, remove boilerplate, reduce chances for making programming errors

## Runtime

- The OpKind CPU/GPU is a bad system that doesn't really work. Need to find a better way to only flush gpu command encoder when needed. (cf for example the TODO(OpKind) in op_image_size.rs)

## Profiling / Benchmark

- Setup profiling, get a nice graph of what happens on all threads (notably each render loop thread)
- Profiler that tells the user for each Operation the perf, to help users and devs find problems in their project (ideally also show benchmark result of the UI nodes (aggregate if 1 UI node generated many runtime Operations))
  - The true thing is we should see the generated OpSequence, and then each Op has its profiling info. This is what is truly happening, no weird "mapping 1 or many ops to 1 or many IrNode"

## Error logging / debug options

- Debug Option is just a Variable in a blackboard ? (probably not the main blackboard, but another on the side) We can reuse the Even type for buttons Debug Opt, and Boolean for toggle Debug Opts
- read the TODO(Error)
- review the bail! macro, apply it everywhere if we like it (is it a good idea ? i feel like it obscures the code. But if it's standard rust practice keep it)
- Revisit the guideline saying we should both debug_assert then return an Err, it's annoying sometimes
- setup proper error handling system
- maybe the distinction between user-facing errors and dev errors can be at the level of the Error enum : we know that some variants are for users, other for devs, and the low level function that returns the error doesn't have to know about that choice (one caveat : maybe sometimes the same error type can be shown to user or not. But maybe in that case we add a bool to that variant of the enum ?)
- `dir_has_entries` should return an internal error when dir is not found / no right to read
- always return Errors; avoid `debug!`, logging, etc.; never silently ignore errors / empty-options returned by a call to a function / library
- "debug options" system (claude should feel free to create some, also it can use them for debugging (need a way to enable / disable them programmatically) Claude should know the list of them to know the debugging tools available to it when it needs to debug something) ((cf `69-MCP - HTTP - AI Agent Integration.md`))
  - Criterion for the system:
    - can set them via CLI flags
    - can set them programmatically
    - can set them from the UI, and they are serialized (is it a good idea ? it would conflict with setting them from CLI. And do users want it ? They probably only enable it because i tell them to, and then they forget to disable it. If we do so, we should make sure that useful things like framerate are not in debug options)
    - each app has it's own
    - each "module" can declare it's own, so that eg any app using the Compiler crate gets the Compiler debug options
    - must be very easy to add new debug options (use macros ? or a stringly-typed system)
  - debug option to print whenever we rerender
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

## Comm

- update alternatives.to wording
- Announce our new Bluesky and Twitter accounts!

- Mettre le trailer de Lou plus haut dans le site

- mettre logo coollab dans tous les matériaux de comm ?
- donner les accès drive coollab à Claude, pour qu'il puisse m'aider à organiser les vidéos ? Et / ou faire en sorte qu'il ait plus facilement accès aux matériau de comm, et qu'il sache qui fait quoi (où est la banière qu'on utilise partout, etc)
  - Passer toutes les images du drive sur le monorepo Coollab ? La place devrait être ok (c'est cb de stockage git lfs gratuit ? est-ce qu'on en a même besoin ? Est-ce qu'on va atteindre la limite de taille repo github ?) Et on garde juste les vidéos sur le drive, puisque de toute façon Claude pourra pas les utiliser. En tout cas au moins faire que Claude puisse m'aider à upload les images sur le drive. Mais je pense qu'avoir tout dans un repo git est pratique pour moi
  - chaque post teaser / new feature doit dire "Try it now in early access" et donner lier vers patreon / crowdfunding, ou lien pour wishlist sur steam (on met en gratuit sur steam, juste on dit aux gens de wishlist pour que ça fasse de la comm sur steam si ils nous mettent en avant pck on a plein de wishlist? et puis ça)
  - Et il faut avant chaque post avoir build la nouvelle version beta pour que les gens puissent la tester immédiatement
- voir avec claude pour décider d'une plateforme de crowdfunding (OpenCollective ? Patreon ? les deux ? une autre ?) avec claude ça devient réaliste de cross-post et de gérer plein de platformes. Aussi quelle est la meilleure stratégie crowdfunding ? Donner accès aux versions beta ? Meetup avec dev, pouvoir donner feedback et idées, etc ? Ptet tous les articles sont toujours publis (cross-postés sur le blog) et comme ça ils teasent les features, et ça c'est pour les patreon uniquement l'early-access
- consider Product Hunt, cf PixieEditor https://www.producthunt.com/products/pixieditor?utm_source=other&utm_medium=social
- maybe split AGENTS.md into a file dedicated to code, and one dedicated to comm / website ? we already have the website/README for website instructions

### Launch-moment platforms: Steam + Product Hunt

Neither page exists yet, and both are deliberately deferred to a launch moment (a public release / a "1.0"), not a rolling channel:

- **Steam** - a store page (Krita-style: free, optional paid). Worth it for distribution + wishlists, but it's a real commitment (Steamworks onboarding, the $100 fee, store assets). Create it when we're ready to sell/distribute, then announce via its dashboard (no API).
- **Product Hunt** - a one-off launch day (cf. PixiEditor). Pick the date deliberately, prep the gallery + maker comment (`/cross-post` produces `product-hunt.txt`). Fully manual.

When either goes live, add it via `/update-link` and flip its row in `brand/links.md` from *planned* to live.

## Cleanup

Ask Claude what other good dev practices / workflows we have not setup yet for the project (maybe some AI specific ?).
- Telemetry -> but people don't like it
- Launcher -> for later, for now people can buy on steam to get auto-updates
- Button "Report bug" that sends us the logs and a message from the user, and their project file
- Project save (with retrocompatibility ?)
- User Settings
- Les Commandes il faut les mettre en place relativement tôt, et les tester
- Command Palette is very nice, with fuzzy search, and recent commands
- Profiler

##

- Generate node thumbnails

## Docs

- reorganize structure of the docs folder ?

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
- tell it that we are cross platform and shouldn't accept something that works just on windows 
- 14573 760
Build a nice resolution picker, with presets and ability to save your own, and ability to scale (eg use 1080p, but then halve resolution)

##

- make a crate with all our wrapper ui on top of egui, so we can reuse it in all gui apps (test app? player?)
- Coollab on Raspberry Pi !
  - [This model is the cheapest](https://raspberrypi.dk/en/product/raspberry-pi-5-1gb/), just need to check if 1GB of Ram is enough to run Coollab (especially when loading some images, and doing some python cpu stuff (can we run python on raspberry ? Or do we stay limited to Lua ?)) NB: all Raspberry 5 have the same GPU
  - Dow e need to make a build of Coollafor RaspberryPi ? Or can it run the standard linux exe ? (appimage/flatpack?). Maybe we do a WASM/WASI build of Coollab to support all platforms that we don't provide native builds for directly ? => Yes it's standard linux, but ARM architecture (not x86 like most PCs) maybe we need a special build for that ?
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
- start implementing switcher: nice UI, transitions, layering effects on each other, and handling the Runtime implementation of a Switcher
- export Coollab 1.x to ISF (could even do multiple ISF in a row if we have a Caching node)
- hot reloading of images (make a note for later to disable in Perform mode? but some funny setups might depend on that (e.g. another system modifies the image on disk and the user expects it to reload) Its probably fine to always be hot-reloading (but keep a note of that design decision))
- for switcher node we should have a Subgraph node. Maybe then we remove the IrGraph class completely and move all the code to the node? This avoids duplication. And by default instead of storing an IrGraph for each Output, either we store a `dyn Operation`, or we hardcode the fact that it's always a `Subgraph`
- Implement switcher node, with transitions. It decides which subgraph(s) to execute and then optionally blends them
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
- [[Image Switcher (Launchpad Node)]]. The plan is to test that feature, which is the big highlight of 2.0, and be able to demo it to people quickly during the [[Crowdfunding]]. And then the rest of the compiler will be built later, but for now with [[ISF]] we already have enough generators and modifiers and transitions.
	- start implementing switcher: nice UI, transitions, layering effects on each other, and handling the Runtime implementation of a Switcher
	- for switcher node we should have a `Subgraph` node. Maybe then we remove the `IrGraph` class completely and move all the code to the node? This avoids duplication. By default instead of storing an `IrGraph` for each Output, either store a `dyn Operation` or hardcode that it's always a `Subgraph`
	- Implement switcher node, with transitions. It decides which subgraph(s) to execute and then optionally blends them
	- For post-process switcher, the sub-graphs need the input image — probably need a new texture source with the ID of the "pin" inside the switcher, or point them directly to the right Operation in the parent graph at compile time
	- How do we share the command encoder between the parent and child graph?
	- Maybe the pull model was better instead of topo sort? There was no need to struggle with a special case for subgraphs (but maybe multithreaded CPU nodes would become a problem?) Can we even go back to a pull model now with the current architecture? Or is topo sort way too useful for all things we have done?
- Coollab 1.x Export to ISF — could even do multiple ISF in a row if we have a Caching node. See [[Export ISF from v1]] for the v1→v2 specifics
- [[Serialization]]
- Background for all web panes, and default preview to a black texture instead of transparent when we haven't rendered anything yet
- [[Scene]]
- [[Mapping]]
- Output to wifi (LED)
- Choose a [[License]]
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