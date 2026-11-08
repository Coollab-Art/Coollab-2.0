Out of the editor and the library until its [[Pin Semantic]] redesign brings it back: `DtnSwitcher` and `OpSwitcher` stay, with their graph tests, but no node places one.

![[{4BFFEB1F-6A6D-4489-8451-AD5CF882E586}.png]]

~~Un Image Switcher, pendant une transition, si au moins l'une des deux scènes est un [[Post-Process]] alors il doit générer les deux images en s'appliquant au layer d'en dessous, puis ensuite transitionner entre ces deux images. Alors que si les deux images sont des générateurs, alors on peut transitionner les images, et ensuite seulement blend avec le layer d'en dessous~~

~~Ou alors on dit qu'un Image Switcher peut seulement contenir des générateurs et pas de Post-Process, et on fait un Post Process Switcher à part (qui éventuellement peut contenir des images, qui seront comme "post-process" en se blendant à l'image d'en dessous). Car je pense que le cas où on veut à la fois des post-process et des générateurs dans un même switcher est très rare.~~

=> We probably don't need post-process switcher, instead users can apply all their post-process at once (as layers/nodes) and have a number that masks some of them.
It might look confusing for users if they can put a post-process in an Image Switcher (since it can synthesize an Image): it won't apply to the layer below, but instead always apply to the default image. Maybe we only show the user-created scenes, and the Image and Video and Webcam and Spout nodes ? And a "Create new scene" button. But do we also show Image scenes imported from the [[Marketplace]]? Not if they are a small building block, but yes if they are a big standalone generator. Maybe it's an option that you specify on each scene?
Or maybe we show all Image generators, and only Image generators, since they are never really small building blocks.
Or maybe post-process never show up in the [[Nodes Menu, Categories]] when we are looking for an Image, because they are rarely interesting on their own.
Same for [[Shape Switcher]], it wants to see all Shapes and only Shapes (and Curves !!)

Un switcher doit aussi pouvoir gérer le cas où on le désactive totalement (aucune image / post-process sélectionné)

We would also have [[Text Switcher]], [[Shape Switcher]] (with [[Shape Transition]]s), etc.

How would a Shape Modifier Switcher work?
Is there an equivalent of [[Porter-Duff]] for Shapes? Synthesizing a Shape Blend / Transition from more basic building blocks?

Putting Image Switchers inside an Image Switcher allows for "pages"

- [ ] We really need [[Preload]] to avoid lag when switching scene if it has images, videos, or even just big shaders
- [ ] The OpSwitcher holds subgraphs, and decides which it renders. The only downside is we can't reuse an operation across subgraphs and with the parent graph, but it's okay, expensive things are already shared (eg Image Library) **except UBOs aren't shared!! (Are they even expensive ? Would they even be shareable if everyone needs its own list of variables?)**
- [ ] How do we set the transition effect? It can either be hardware blending for basic things, or running a shader for complex effects. It needs to be a graph because the transition could technically need several shaders / shader passes, + it's uniform buffer, input images, etc.
	- [ ] New operation: OpHardwareBlending (can be used for transitions and also for layers)
- [ ] The node output cache should be stored on the graph, so subgraphs can have their own (maybe not necessary, maybe they receive the cache as part of the ExecutionContext)
- [ ] Graphs need to have some optional inputs, eg the transition graph will take two Images and a Percentage
	- [ ] Does it take Data or NodeId as input? Data makes it so it depends on less things. But then for the graph to know if it's input Data has changed we probably need a UUID on the Data (and it completely replaces the version system?)
	- [ ] A Data should be a piece of data that never changes, and we always recreate it if data changes (it's only an Arc to an actual resource anyways so recreating is cheap). BUT problem if we want to eg reuse a buffer and only update a small part of it
		- [ ] Maybe the Version is on the Data? The Data tells others if it might change or not. If we update the data of the underlying buffer we need to bump the version of the Data (and invalidate the other formats/conversions of that data, ideally only the right region that has actually changed (eg we change a small part of the CPU image, and we know when converting to GPU to only update the part that was trashed))
	- [ ] How does the runtime know if we are passing the same Data or not? Version does not help, because two different data could be on the same version 0. Maybe Transition Percentage is passed to OpSwitcher as a regular node (either a Variable source, or something more complex) (Or it uses a Source instead to avoid unnecessary caching that nodes have)
	- [ ] Maybe instead of increasing a version number we generate a random number/UUID (is it a performance problem?)
	- [ ] Data already have a version no? Don't add a UUID on top of that because they get recreated all the time. Simply the version becomes random (or graphs find another way to know when we switch input data)
	- [ ] How costly is it to generate of few 100s of random number every frame?
	- [ ] Btw if we want a preview of a clip before switching to it, we can just render its graph at a small resolution
	- [ ] New source: GraphInput(index), references an input pin on the graph

### Do we want a fixed UI, or should it just be a big node in a graph, in which we can zoom in and out?

**Pros for zoom:**
- We can zoom in and out of individual cells like in TouchDesigner
- We can have pins on the side to control properties of the launchpad via the graph, like any other nodes
- Effects that should apply no matter the current scene can simply be applied to the output of that node
- Each layer inside the launchpad could simply be a regular [[Layer]], and we stack them on top of each other to mimic the [[Resolume]] launchpad. This reuses existing features instead of hardcoding a new one, and we can now apply effects on a given layer by using the output pins of that layer, or by inserting a layer between those [[Launchpad Layer]]s. And each layer will also have input pins to control e.g. the transition speed inside that layer
**Cons for zoom:**
- Makes the UI not quite as nice, since it won't fit nicely into the screen

So a "Launchpad Scene" would be just a regular graph scene, with a Launchpad Node in it (it could still have its dedicated button in the [[Scene creation menu]] to make it clearer to users that it exists, with a tooltip saying that there is nothing special about that scene)
###
- [ ] We can change scene by pressing a Midi button. But when pressing a button that is not mapped, it should not switch to black, like it does with the current "Midi Multi-select" node
- [ ] Replacing the "Midi Multi-select" node will be very nice because it's very laggy, both at compile time, but also runtime because of all the `if`s
- [ ] Columns represent a stack of layers (https://youtu.be/juRvX4XtOkk?t=206). We can have several image scenes, with classic blend modes, or post-process scenes
- [ ] To easily control this from OSC, maybe the "Current scene" of each launchpad is shown as a global [[Variable]] in the [[Blackboard]] (maybe in a second table, of "built-in" variables, that will immediately have an effect in Coollab if you change them). It's nice because it allows users to see the name of the variables they can change (and also have a place where they see all the variables they can control). But it might get cluttered, so we need search functionality? And ability to pin variables?
- [ ] Preview of the scene before actually playing it
- [ ] Right-click on an empty cell => "Create new Scene"
- [ ] When creating a new project, it should start with a Launchpad, and a few demo scenes in it (for all the features: 2D, 3D, particles, etc.) ([[In-app Demo, Examples]]) And the first time you open Coollab there should also be a little guided tour explaining that you can zoom into scenes

---

## Followups from [54-Switcher Node](../../post-mortems/54-Switcher%20Node.md)

- **Version optimization** ([[Performance]]): Hash `active_subgraph_index + active scene's output version` instead of `AlwaysChanges`.
- **Thumbnails**: Scene cards should show a preview thumbnail (render at small resolution).
- **Graph outputs are not settled**: Currently `output_node_index` lives inside `Function` and `execute_graph()` returns `Option<Data>`. But graphs could have 0 outputs (side-effect graphs, e.g. Lua updating Blackboard variables), 1 output (current), or multiple outputs (e.g. image + depth, multiple output windows). Points toward decoupling outputs from the graph: `output_node_index` should probably live outside `Function`, with the caller specifying which node(s) to read from after execution.

## Open after [180-Switcher Selector and Transitions](../../post-mortems/180-Switcher%20Selector%20and%20Transitions.md)

- Only a plain `mix` crossfade ships in `res/Library`. The ten gl-transitions ISFs (cell flip, doom screen, page curl, ...) sit in `src/tests/src/isf_tests/transition/` and are MIT with a `CREDIT` field - do we ship them as nodes too? A curation and licensing call, not a technical one. Without them the transition menu has exactly one entry. See [[Transitions]]
- A transition can only be picked from the node library. It should be able to be a [[Sketch Node]] / a user-authored graph, once a graph is exposed as a node - which is the same mechanism the scenes want
- Only one transition per switcher, applied to every switch. Per-scene incoming transitions (Resolume-style) were deliberately deferred until the single-transition case proves out
- The transition's duration is a pin defaulting to 0.5 s. No easing - progress is linear in time. An easing curve belongs on the transition node itself or as a curve on the pin?
- Nothing drives `reset_time_on_scene_change` from the UI yet: it is a pin, so it becomes a blackboard variable, and there is no inspector row for it. Whether restarting the incoming scene's time should even be the *default* is unsettled - which is why it has no snapshot test pinning it
- The switcher's state changes after its key is computed (`KeyKind::Switcher` keys it by its state's version, which its own run moves), so around a selection or crossfade change it and everything downstream of it run three times instead of once. In the [[Pin Semantic]] redesign, decide the selection before the key pass (`223-Step and Render.md`).
