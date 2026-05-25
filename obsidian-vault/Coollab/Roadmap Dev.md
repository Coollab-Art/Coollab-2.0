## Cleanup

### Tests / CI

- always run tests after changes that might change things. Especially ISF tests it's never ok if the image changes significantly, because we should always match what the reference ISF implementation does. And also run them once in the end-session-recap if we have not done it before
- setup tests for all the new features
- Tell Claude to add unit tests as much as possible (especially for the compiler). And also snapshot tests (this should maybe go to code-review ? But actually it should do **TDD** and write tests first and work with that)
- Setup CI? (maybe can't until the repo is public, otherwise we would have to pay)
  - Run snapshot tests every night if there were commits(and also allow manual triggers)
  - Also make new nightly builds every night/week, so that our patreons can have access to them immediately!
  - (To release executables, cross-compile from Linux to all targets ? (gets tricky with ffmpeg))

### Error logging / debug options

- review the bail! macro, apply it everywhere if we like it (is it a good idea ? i feel like it obscures the code. But if it's standard rust practice keep it)
- setup proper error handling system
- `dir_has_entries` should return an internal error when dir is not found / no right to read
- always return Errors; avoid `debug!`, logging, etc.; never silently ignore errors / empty-options returned by a call to a function / library
- "debug options" system (claude should feel free to create some, also it can use them for debugging (need a way to enable / disable them programmatically) Claude should know the list of them to know the debugging tools available to it when it needs to debug something) ((cf `69-MCP - HTTP - AI Agent Integration.md`))
  - debug option to print whenever we rerender
  - those logs like `debug!("Loading image from disk: {}", canonical_path.display());` should be enable by a debug option ? Or always present is fine ?
  - debug option to output the runtime graph as a standard graph format that we could then preview (we could even use a web package to preview it in-app)
- guideline: error messagess should be explicit and give as much context as possible, and propose potential solutions to try (or say that it's likely a bug and should be reported to the devs)
- cleaner logging: log file inside dev dir, allways same errors in log file and console, and toast in ui in debug mode. Use that crate that allows to progressively add context to error messages (cf that video about error handling)
- make debug print also show in console
- Make a trait, impl it for `Option` and `Result`, with methods `log()`, `log_and_panick()` ??
- go ahead and fix all the simple TODOs, especially error logging (once we have that proper system in place)

### Comm

- review instagram posts for 2.0 announcement
- enable blog + make insta post
- maybe release date plus tard que l'été, genre décembre (Noël)? ca laisse le temps de faire monter la hype, les gens se disent pas "ah bah ça sort gratuit dans 2 mois de toute façon", et aussi d'après mon community manager (eva) l'été c'est pas le meilleur moment pour faire du crowdfunding, les gens sont en vacances, ils sont moins sur les réseaux, etc Et puis ça nous laisse plus de temps pour bien dev le truc x)
- post (blog + RS) "meet the team", faire une présentation de moi, de benoit, et de tous les stagiaries ! Et d'anaïs !

- mettre logo coollab dans tous les matériaux de comm ?
- donner les accès drive coollab à Claude, pour qu'il puisse m'aider à organiser les vidéos ? Et / ou faire en sorte qu'il ait plus facilement accès aux matériau de comm, et qu'il sache qui fait quoi (où est la banière qu'on utilise partout, etc)
  - Passer toutes les images du drive sur le monorepo Coollab ? La place devrait être ok (c'est cb de stockage git lfs gratuit ? est-ce qu'on en a même besoin ? Est-ce qu'on va atteindre la limite de taille repo github ?) Et on garde juste les vidéos sur le drive, puisque de toute façon Claude pourra pas les utiliser. En tout cas au moins faire que Claude puisse m'aider à upload les images sur le drive. Mais je pense qu'avoir tout dans un repo git est pratique pour moi
- setup un workflow pour que Claude m'aide à faire des jolis posts pour les différents réseaux sociaux ? Ou juste faire les matériaux image/vidéo et après je passe à Benôit et il gère ?
  - Et écrire des articles de blog, et les cross-post sur patreon (etc ? maybe mastodon ? maybe making short teaser post on instagram with images of the new features ?)
  - chaque post teaser / new feature doit dire "Try it now in early access" et donner lier vers patreon / crowdfunding, ou lien pour wishlist sur steam (on met en gratuit sur steam, juste on dit aux gens de wishlist pour que ça fasse de la comm sur steam si ils nous mettent en avant pck on a plein de wishlist? et puis ça)
  - Et il faut avant chaque post avoir build la nouvelle version beta pour que les gens puissent la tester immédiatement
  - Bouger le wording de description Coollab ici pour que Claude sache le réutiliser (avec des versions plus ou moins détaillées) Aussi ça pourrait être bien si il connaît tous les endroits où on a mis ce wording (alternatives.to, etc) pour pouvoir l'update dès qu'on le change, ou au moins me dire d'aller l'update. Lister tous nos sites/comptes à Claude pour qu'il ait le full pitcure.
- voir avec claude pour décider d'une plateforme de crowdfunding (OpenCollective ? Patreon ? les deux ? une autre ?) avec claude ça devient réaliste de cross-post et de gérer plein de platformes. Aussi quelle est la meilleure stratégie crowdfunding ? Donner accès aux versions beta ? Meetup avec dev, pouvoir donner feedback et idées, etc ? Ptet tous les articles sont toujours publis (cross-postés sur le blog) et comme ça ils teasent les features, et ça c'est pour les patreon uniquement l'early-access
- consider Product Hunt, cf PixieEditor https://www.producthunt.com/products/pixieditor?utm_source=other&utm_medium=social
- maybe split AGENTS.md into a file dedicated to code, and one dedicated to comm / website ? we already have the website/README for website instructions

### Docs

- reorganize structure of the docs folder ?

### Profiling

- Setup profiling, get a nice graph of what happens on all threads (notably each render loop thread)

### PR/publish

- publish ISF extension
  - add ISF icon to vscode extension once vidvox answers
  - Make a publisher account at marketplace.visualstudio.com with the coollab publisher name
  - add this extension to recommended extensions for the repo
- PR egui: the documentation of "add_visible_ui" says "greyed out and non-interactive
- PR to naga for all our branches (check if there are existing issue / PR related to this) => code review: apply all good practices, check how it's done elsewhere in the codebase, when linkinh to the spec give a link to the exact part
    > Hi! Here is a PR for naga! I'm starting with small ones but I would really like to get involved into improving the GLSL frontend as I need it for a personal project. So any advice / good practices are welcome as I learn the codebase and get ready to tackle bigger PRs! (I'm creating a VJ app where you can import ISF shaders, so I need to make sure that we support any random glsl shader found on the Internet)
- publish our DATE ISF shader on the online ISF browsing site

##

- start by a UI for the runtime graph, where we can see caching, what is rendering and what is not, each frame. Also view the output of each node (texture, or number, or buffer)
  - Also allow to create/edit runtime graphs from that UI
- Generate node thumbnails

##

- support running debug exe outside of the ide (node path problems)
- compile_isf starts to be a bit of a big file, would be nice to split it a bit, maybe extract a file with some more generic OpenGL code handling (will be reused in the future by a ShaderToy compiler, etc), generic source code handling (e.g. replace_keyword, etc.) Also do the TODO in isf.rs telling to move it next to compile_isf.rs. Also the generic glsl code handling is duplicated between fragment and vertex shader (opengl_to_vulkan_compat, reorder_functions, etc.). NB: all these compat fix should only be applied to glsl code that comes from external sources (ISF, Shadertoy,etc), for Coollab nodes (even if written by users) (even if in glsl) we should be strict, because the dev writing the node will see the errors and can fix them easily, unlike the user importing an ISF from Internet. Also i wonder if, given all the text-based hacks we had to do, it wouldn't be better to have generated some sort of AST once and for all. There are probably libraries that exist for that, or maybe we can write it ourselves if existing libraries struggle on the same edge cases as naga ?
- also can we optimize ? I think there are many times where we go over the whole shader code to do text replacements (if it's not a big perf problem then keep it as is the code is simpler)
- investigate quality of hash used when choosing var id (important, saved in project file)
- sometimes we use version(), sometimes we use hash, maybe always using hash is better? But how to handle "always changes"? (nb: that always/never/maybe enum is annoying because we often have to convert it to a single version number)
- tell it that we are cross platform and shouldn't acceept something that works just on windows 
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
- Reuse Group 0 bind group across passes: create a runtime node responsible for creating the bind group (separate from the one creating the uniform buffer)
- hot reloading of images (make a note for later to disable in Perform mode? but some funny setups might depend on that (e.g. another system modifies the image on disk and the user expects it to reload) Its probably fine to always be hot-reloading (but keep a note of that design decision))
- for switcher node we should have a RtnSubRuntimeGraph node. Maybe then we remove the RuntimeGraph class completely and move all the code to the node? This avoids duplication. And by default instead of storing a RuntimeGraph for each Output, either we store a `dyn RuntimeNode`, or we hardcode the fact that it's always a `RtnSubRuntimeGraph`
- Implement switcher node, with transitions. It decides which subgraph(s) to execute and then optionally blends them
- For post-process switcher, the sub-graphs need the input image? We probably need a new texture source with the ID of the "pin" inside the switcher, or maybe we point them directly to the right RuntimeNode in the parent graph at compile time.
- How do we share the command encoder between the parent and child graph?
- Maybe the pull model was better instead of topo sort? There was no need to struggle with a special case for subgraphs (but maybe multithreaded CPU nodes would become a problem?) Can we even go back to a pull model now with the current architecture? Or is topo sort way too useful for all things we have done?
- a RuntimeNode could output several textures (e.g. a 3D Render has both color and depth). Maybe for now we just create a dedicated RuntimeData type? I don't think we would have a node creating two color textures, especially since they are supposed to be quite atomic

##

- [[ISF]]
	- publish ISF extension
		- add ISF icon to vscode extension once vidvox answers
		- make a publisher account at marketplace.visualstudio.com with the coollab publisher name
		- add this extension to recommended extensions for the repo
	- publish our DATE ISF shader on the online ISF browsing site
	- compile_isf is getting big — split it. Extract a file with generic OpenGL code handling (will be reused by a ShaderToy compiler etc.) and another with generic source code handling (e.g. `replace_keyword`). Also do the TODO in `isf.rs` telling to move it next to `compile_isf.rs`. The generic glsl code handling is duplicated between fragment and vertex shader (`opengl_to_vulkan_compat`, `reorder_functions`, etc.) — extract that too. NB: all these compat fixes should only be applied to glsl code that comes from external sources (ISF, Shadertoy, etc); for Coollab nodes (even if written by users, even if in glsl) we should be strict, because the dev writing the node will see the errors and can fix them easily, unlike the user importing an ISF from the Internet
	- Wonder if it wouldn't be better to generate some sort of AST once and for all instead of text-based hacks? There are probably libraries that exist for that, or maybe we can write it ourselves if existing libraries struggle on the same edge cases as naga?
	- cleanup ISF download code
		- how easy would it be to create the same UI in Dioxus?
		- button "Add to collection" with a tooltip saying it copies file locally
		- make isf module private again? And expose something at the compiler level to load isf?
		- remove `fallback_image_path`
- [[Image Switcher (Launchpad Node)]]. The plan is to test that feature, which is the big highlight of 2.0, and be able to demo it to people quickly during the [[Crowdfunding]]. And then the rest of the compiler will be built later, but for now with [[ISF]] we already have enough generators and modifiers and transitions.
	- start implementing switcher: nice UI, transitions, layering effects on each other, and handling the Runtime implementation of a Switcher
	- for switcher node we should have a `RtnSubRuntimeGraph` node. Maybe then we remove the `RuntimeGraph` class completely and move all the code to the node? This avoids duplication. By default instead of storing a `RuntimeGraph` for each Output, either store a `dyn RuntimeNode` or hardcode that it's always a `RtnSubRuntimeGraph`
	- Implement switcher node, with transitions. It decides which subgraph(s) to execute and then optionally blends them
	- For post-process switcher, the sub-graphs need the input image — probably need a new texture source with the ID of the "pin" inside the switcher, or point them directly to the right RuntimeNode in the parent graph at compile time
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
	- Handling bind groups for textures and buffers in the Runtime Graph
	- Runtime Graph with several shader passes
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
