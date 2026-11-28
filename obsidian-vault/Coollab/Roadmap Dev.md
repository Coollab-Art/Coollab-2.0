## Laying a solid foundation for the Editor, doing all the big systems that get more and more costly the later you do them, and that help development as soon as they are in

### Thumbnails

Cache them on disk to avoid recomputing on every open?

### User Settings

- make a setting "size for auto-copy asset into project", above that size we ask what you want to do. And when the popup asks move / copy / leave in place, there is also a way to change the setting from there
- currently we save user data (eg ui state like whether the performance button is toggled) in the user settings, we probably need to make a distinction

### Error reporting

serialization will be nice to save eg the mail they entered so they don't have to type it all the time (needs to be serialized as user data, not project data)
next to the optional mail field, say that this report is otherwise completely anonymous
details = what do we collect?

### Split editor / window / Async runtime

- share one runtime between all the output windows ? How does it work if each has its own render loop schedule?

- What is the proper way to handle vsync ? Respecting the vsync the screen wants, not an arbitrary 60 number
- `CommandContext` grows by one field, one positional `new()` parameter and two threading lines at its construction sites in `editor_state` for every menu or dialog a command can open (`palette`, `nodes_menu_request`, `image_export_dialog`). Group the editor's view state into one struct passed as a single `&mut`?
- how to make sure the runtime rendering doesn't conflict with ui rendering and slow it down ? Especially since they share textures (the UI displays them). (I think the Task System already solved this, at least partially)

### Claude setup

- a command to create a new project / import all my usual guidelines and commands in a project, two types of projects : quick simple things where you can push etc, and big important things where we care about quality

### Perform mode / Play mode

- to distinguish "editing a slider in the editor" vs "editing the value during a show, like via midi or osc or timeline or script or trigger etc" maybe we have a Play mode like unity ? This would also prevent people from forgetting to switch to perfmor mode / on-air before a show. This clarifies : you can edit varaibles during a show, and when you stop it everything is back to initial state, ready to be played again from the beginning. The thing to avoid : it's confusing in Unity when you edit something during Play, and then at the end of play you lose your edits. Maybe we have two separate panels: everything changed in the editor, even during play, is persisted, and you have a separate Perform panel whose edits are only for one Play session ?
This also maybe clarifies the question of the VariableRegistry which is both a runtime concept, and also manipulated by the editor. Maybe instead we keep the two worlds separate ? Maybe this even means Editor could be done with web tech, since VaraibleRegistry is purely a Player concern, which can have its ugly debuggin ui in egui. Maybe all the nice editor stuff is done in web, and all the debug tooling and Player UI is done in egui ? BUt probably complicates things, and ideally we wouldstill reuse the same Variable widget (eg slider for float variable), and variable types to edit both in the editor and at runtime. Maybe we even keep a single VariableRegistry, and startng Play just makes a copy of the variable registry so edits done during play don't affect the original in the inspector ?
The Play could start a new window(s) of the Player, so that the editor stays separate, and starts a Player process when it wants to play. This way it is the exact same mode as if the player was started directly from the project, without going through the Editor
Problem : it might be too complex of a system for people who just want to patch and hack around. The unity model is better for big projects, profesionnal users. We would lose the immediacy of "i midi learn this slider, and now i can move it with my controller". Or maybe we keep the "immediate mode", and also have a dedicated Play mode that oopens the proper fullscreen window, so people are still forced to use it, it still properly enables perf optimizations, and doesn'tt persist anything that happens during Play (unless it was edited manually via the editor)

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
	- Make the Editor crate build without `winit` / `egui-winit` outside its platform shell (`editor::run` in `lib.rs`, `editor_window.rs`), so the rest gets checked for the browser too. `EditorState` no longer needs a window, but still takes a `winit::Window` as the file picker's parent
	- Versioned project files with migrations, rather than forbidding saves on the web
	- WebGPU gaps: no `POLYGON_MODE_LINE` (wireframe renderer), `FLOAT32_FILTERABLE` is optional; `cosmic-text` can't reach system fonts, so bundle them
	- Where a browser build gets the node library and a node's sibling files (`.vs`, IMPORTED images) from: embedded, or fetched

- need to run all the tests (eg UI tests) in Browser too, on top of windows+mac+linux (do we need to test each browser separately ? Chrome+Firefox+Safari at least? Since every other browser reuses the core of one of those three right?)

### Tests

- every node that ships with the actual Coollab editor should be snapshot tested to ensure it always renders the same (same code as thumbnails, a modifier gets a standard test image it applies to (might be a different image than from thumbnails: thumbnails want to be aesthetic and showcase the feature properly, tests with simply want to use test pattern? Or maybe its better to use the same rendering as thumbnails exactly, ensuring thumbnails always render the same))

- Fuzz and property tests. They are what actually enforces your "never panic" rule:
  - random graphs, asserting codegen returns Ok or Err and never panics;
  - cargo-fuzz on the ISF and GLSL parsers and on the project loader.

- src/tests is actually just the tests for the runtime / renderer, so maybe it should move inside that crate? The UI tests live inside the editor, etc

- should all of the effects we ship in the editor be snapshot-tested too ? I think so. Don't duplicate them in the tests folder, instead the test app should grab them somehow from the editor folder. Also make sure we don't duplicate too much, keep the complex tests in the test folder only if they were showcasing a bug we fixed, otherwise if it's already in the editor it shouldn't be in tests too. Eg some (all?) of our transitions will be in the editor already so we can remove them from the tests. 

- setup tests for all the new features
  - for audio features, test with 1, 2 or 3 channels per audio data, so we can verify if `DtnForEachColumn` works properly
  - How to test audio input features ? We can at least test input from audio file, and also test volume and fft on fixed audio data. And ideally they output a string into a file, it's easier than to output an image (but NO, it's harder to visually confirm if the output is correct or not)

- Multithread: each test is a task, run on a thread pool => NO, makes it more complicated, risk of tests interfering (eg if a test needs several threads), and risk of bugs. And they mostly are gpu-bound anyways so it probably doesn't save much time?

- "Export as test" command from UI, takes the current scene, saves just the compiler representation of it (nodes, without their position) ("UiGraph").

### No Sleep

eg when exporting video you can turn the screen off but keep computer running
during Play you must keep the screen on

### Localization

- Do I want to do it?

## What does it take to finally make some cool creations? (i.e. what does the PTUT want, but that is not a priority in terms of saving time in the long run)

### Make a selection of useful ISF effects

- Don't ship full-effect ISFs, just small helper ones like Blur and other post-process effects, and maybe base generators like Noise.

### Let people import their own ISF

- In release  (or should it be a separate flag?) don't hot reload the built in nodes, only the folder with the ones added by the user. Should we include_dir! the built-in nodes to bake them in the exe? If there are many isn't it a problem?

### Reintroduce v1's nodes? Or export scenes from v1 to v2

### Expose 3D nodes

### Audio-reactive

- revive the existing features
- bpm detection (or at least manual set / tap), timeline units expressed in bpm? and something that sends an event in sync with the beat, every each bpm
- select frequencie range you react to
- make sure we don't hit max texture/buffer size, how do we pass very big buffers? (maybe buffers can be bigger than textures? otherwise split into two buffers/textures, but what about sampling at the border? Maybe ISF using textures for audio is a bad idea, and except for ISF we use buffers for our audio data)

### Particles

- A particle system steps through a call placed inside its scene, every frame in substeps at a minimum rate of R Hz, R a scene input defaulting to the maximum over its rules' minimum rates; its rules are written dt-independent and nothing is interpolated (the call's mode and why not a fixed rate: `272-Substepped Calls.md`)
- Maybe in the particles menu we grey out the rules that would override something already init/updated by another rule. And maybe if you place it it automatically disables the other one?
- also animating the vertices of a mesh as particles would be cool. A mesh is a Bundle of Tables (`{vertices, triangles}`), which Bundles allow since `255-Bundles Erased at Codegen.md`: animate the vertices' position column and keep the triangles the same
- Would be nice to have presets / examples with a few rules already setup, so you can learn. This is it's whole system on its own, not specific to particles
- Init particles from image (only the opaque parts, and inherit color)
- both 2D and 3D particles (how to implement effects independently of the dimension? Since they are very similar between 2D and 3D in most cases)
- Particle rendering with order independent transparenct ? Moments etc ? And/or just additive ?
- Fun options like colorize based on velocity (maybe need a generic system to get an attribute, compute something from it, then assign to another attribute)
- Each rule is just a floating rect, a sink node with no output pin, but it has input pins so we can drive each param programmatically
- what would the thumbnails of particle rules look like? I guess we have to do icons?
- Optical flow? Not particle specific, just something that detects movement, and then use that to move particles
- Also you can create you own rules by combining several rules and saving them as a "scene", and then import that particule rule scene in another particle scene to apply its effects, and then add stuff on top of it
- Resizable buffers? In case we keep adding particles. It's nice if there is no hard limit (but beware performance!)
- Constrain particles to a sphere / any mesh / any sdf https://youtu.be/WS2Ww6zYgJw?list=PLePEhKFTqrlyKpF6A8-lRgxs05SyrMs9i
- Needs to work with gaussian splats too!
- Particle systems with a finite lifespan? Eg an explosion that spawns particles for a few frames, and then stops, and we can remove the particle system once all its particles are dead. Maybe reuse the duration / finished_event roles?
- Particles that spawn other particle systems (eg fireworks)
- Use cases:
  - starfield hyperspeed passing by
  - mesh dissolving
  - gaussian splat dissolving cf unity effect
  - my vj setup i tap to spawn circles that grow over time
  - people write / send via an app words (or drawings !) and they start floating and bouncing around (maybe we use a webcam and it automatically takes a screenshot when it detects a face and use the face as a particle?)

### Animation features

#### Timeline 

#### Keyframed curves

#### Oscillators

### Passing functions to functions

And injecting code in shaders, v1 style

### Expose Text nodes

### Polish the Switcher

- Having the switcher as a node is cool, but we *also* need a dedicated UI really like resolume's grid where all the space is dedicated to laying out all your clips

### Scenes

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

## Engine / Renderer

### Cleanups

- debug option to output the IrGraph as a standard graph format that we could then preview (we could even use a web package to preview it in-app)

- step in end-session-recap : ask if it's worth writing an article about what we just did. Let me judge most of the time, unless you know it's a small cleanup thing.

- rename input_pins as inpin ? and outpin ?

- update the AGENTS.md section about compiler and runtime to talk about the new concepts.
  - Also, early in the documentation we need to explain all our prefixes (Irn, Op, Dty, etc.)*


- We might still need some ordering between side effects, eg if a node writes a variable and another reads it. Or maybe side effects like writing variables are only done in Sequencer graphs ? Not video scenes ?

- For performance it's important to have lazy resize : eg a LoadImage that we want to render at RenderSize/2 to render in a 4 tile split screen, no need to actually resize image data, the shader of the 4-tile split will naturally do it when sampling the texture. We just need to carry around which resize mode was chosen. It would also allow FlatColor to stay as a 1x1 image, but with a resize mode attached to it telling it to Fill (and when asked about its size it would answer the size port-resize, ie RenderSize).
- Or maybe resizing should be optimized at graph-build time, and runtime doesn't have to worry about it.

### 3D renderer

- the assimp PR has been merged, now point back to the official repo

- need to support various texture format (rgba8, rgba_float32 etc) for hdr textures

- **Frame the scene's bounding box by default**, instead of defaulting the camera's `distance` to 1. Loading a model whose units put it nowhere near that radius currently gives an empty or clipped frame, so every one of the [[3D Renderer]] model tests has to hand-tune a `distance` in its `config.json5` just to see anything - and the 57 tests in `model_tests/_extras_with_no_refs/` have no tuning, so their committed references are mostly empty frames. Landing this means dropping those per-test camera overrides and regenerating those references.
	- Needs the importer to expose the scene's bounds, which is also what [[Decimate]]-style "the user loaded too big a mesh" heuristics would want.

- the benchmark reveals that rendering is very slow : is it shader creation ? Copying mesh data ? Maybe we were wrong to create one shader per mesh and should instead have a more centralized renderer and every mesh goes through it ? Maybe in release it's much better and were are just seeing slow reflection / compilation in debug mode ? Maybe needs the CSE optimizer ?

### Text

- consider using Slug or Tesselation techniques? https://alphapixeldev.com/sdf-vs-msdf-vs-slug-vs-rive-gpu-text-rendering/ https://github.com/AlphaPixel/slughorn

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

### Runtime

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
    - `valid/pointer-argument-into-part-of-variable` touches the validator, not the GLSL frontend: link gfx-rs/wgpu#4540, #6875 and #9969, and expect a debate on gating it by a capability rather than in the WGSL frontend (#7645, `304-Naga Pointer Arguments.md`), and decide whether `wgpu-naga-bridge` sets the capability on the backends that can write it (it maps features, not backends, so the patch leaves it off everywhere)
- publish our DATE ISF shader on the online ISF browsing site

##

- support running debug exe outside of the ide (node path problems)
- investigate quality of hash used when choosing var id (important, saved in project file)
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
- Coollab 1.x Export to ISF - could even do multiple ISF in a row if we have a Caching node. See [[Export ISF from v1]] for the v1 -> v2 specifics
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
	- sometimes we use `version()`, sometimes we use hash - maybe always using hash is better? But how to handle "always changes"? (NB: that always/never/maybe enum is annoying because we often have to convert it to a single version number)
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
- Re-decide on merit the past decisions that cited churn (`AGENTS.md`: churn is never a reason): `42-Naga GLSL Fixes Upstreamed.md` line 47 kept naga's split Image/Sampler types because a combined one "would ripple through every backend"; `166-Internal Errors.md` is already superseded by `204-Error Reporting.md`. Grep `post-mortems/` for "ripple", "touch every", "call sites" when one of those areas is next worked on.
