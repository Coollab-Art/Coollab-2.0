introduce the notion of "cpu node" (eg text layer), and the pins will need to receive cpu values. We would need to have nodes (eg sine wave) who have both a CPU and GPU implementation

nodes like Image, Video and Webcam produce CPU images (and can be implicitly sent to gpu if connected to a gpu pin)

and then nodes like "skeleton extraction" would take that cpu image and process it on the cpu. We could use MediaPipe easily in JS!!!

first thing to implement in Coollab2 : Webcam -> MediaPipe generatees a black and white image of proba of presence -> Threshold -> JFA -> Glow
- [ ] Remove the notion of "Float with alpha". If we need alpha then convert the float to a color
- [ ] Feedback module registers two nodes: GET, and SET which saves the incoming image and outputs it again
![[feedback.png]]

Preview of nodes on hover is great for GET node because setting it as the main node doesn't work since the SET wouldn't be called anymore

- Scenes always only work with image functions: the can only output an Image, and can be given no input (Image generator), one input (Post-Process), to inputs (Blend Mode), or 2 inputs and a percentage (Transition)
- There is no need to support more than that, the Timeline and Launchpad only make sense if they manipulate images anyways. (The manipulation of Shapes and other lower-level objects only makes sense in a graph)
- But then we have to think of another mechanism for Nodes Groups (maybe just something that injects nodes)
- Modules, unlike scenes, need to support any function type since they are inside the node graph (cf the "Mask to Shape (JFA)" node that will output a texture with a SDF baked into it (and we will need to generate a glsl function that properly samples it outside of its bounds (cf what I did at Spiders, linear approximation)))
- So modules are inside the node graph, and scenes are above that (a scene can be a graph, or a timeline, or a launchpad, or layers)
- [ ] Nodes and modules should always output on transparent background, so they are easy to blend with other nodes. But then we need a nicer UI to apply a black background, because currently it would go as the last node, and we would have to break and re-add links all the time to insert things after our Shape but before our Background. Maybe using a Layers scene ? (By default when creating a new project we could have a Graph scene, and a Background scene set to Black, and we would see the Layer scene in a small panel on the side) And then an "Output Config" that would send that Layer scene as the preview. Make it easy for users to replace this final output scene (Layers by default) with a Timeline or a Launchpad. Also a way to preview the scene we are currently editing (eg the graph without the black background). The default Black Background never needs to be cached in a texture, it can be a simple glsl function
- For nodes that have both a CPU and GPU implementation (e.g. Oscillators), to know which version to use we need to traverse the graph from leaf to root (i.e. opposite to the order we use when rendering), and also duplicate nodes if they are used twice
  ![[CPU GPU.png]]
  ![[Pasted image 20251105180706.png]]
- In this second example, since 1 of the inputs of Sine is on the GPU, Sine needs to be GPU, and so Time needs to be sent from CPU to GPU
- ~~Timeline and Launchpad are like any other scene: you ask them for a function signature (e.g. Image) and they give you the ID of the variable containing the image~~
	- OR Timeline and Launchpad are completely custom implemented in the runtime since they are so specific and require a custom UI so users would never create similar scenes in a custom "node" format
	- Then the rendergraph only contains the data (e.g. for a Timeline a list of clips, their position, length, the blend modes (which would be other Scenes (most of the time single-node scenes)))

Image / Video / Webcam should be modules (allows to remove the hack variables in nodes, and to keep them on CPU if needed)

JFA is a module that produces a Shape and not an Image

A Launchpad scene is just a Layer scene with Switcher scenes inside (but maybe still having a dedicated Launchpad scene allows for a better UX?)

The difference between a classic node-graph scene and the Timeline and Launchpad is that the latter have dependencies which change over time. This isn't a problem if we keep dependency eval like it is now: start with the final output, check if its dependencies have changed, and re-render if necessary. This guarantees to render only when needed, this is perfect. (The Video Renderer will need some rework (stop decoding frames once the queue is full: this indicates that people have stopped querying frames))

So the Runtime would go through all the Outputs of the Output Config, each having the name of the scene they want to render, and then find these scenes in the render graph and render them. The render graph is a big list of scenes, and a scene is a graph of Passes, some Passes are a Timeline or a Launchpad.

Scenes / Passes will need to run a bit of Lua in the Runtime to ask to render some specific sub-scenes, and issue render commands to blend them together

Try to keep the Render Graph as simple as possible (to write custom Runtimes)

The Compiler should tag each node of the visual graph, to know which part of the render graph it corresponds to, so when it changes we can only update the relevant part of the render graph, and not trash all the cached textures, restart the particles simulation, etc.

~~Instead of a render "graph", it's just a collection of modules who change variables, and re-run when the variables they depend on change. Everything is a variable (CPU Image, GPU texture, Buffer, SDF baked in a texture, etc.) We could have a "CPU video" variable, and when it changes it triggers the "GPU Video" variable to change (and if only the "GPU video" depends on the "CPU video" then we can clean up the CPU memory after uploading to GPU)~~
![[Pasted image 20251106173837.png]]
- ~~BUT only need to actually re-render if they are used in the final output. So maybe keeping a graph and checking if deps changed is better (+ all the processing pipelines will be running all the time in parallel of that (or only if their output is used in the final output?))~~
  => NO, separate concepts: [[Variable]] stays simple, a [[IrGraph and OpList|IrGraph]] handles complex data and dependencies

Maybe when hovering over a pin, it shows the type (e.g. CPU Image, CPU Number, GPU Image, etc.) It's clearer than using colors or different shapes of pins to indicate the subtleties)

Can't wait for a "Damping" CPU node that receives any CPU value and smooths all changes (but need to make it clear in the UI that it cannot work with GPU value)

For high-performance CPU simulations (e.g. running a "p5.js" sketch to animate 100s of objects), should we compile rust nodes to webassembly, and send the wasm to the Runtime? Or is it fine to have it in Lua for Coollab's use case? We could have a "behaviour tree" or "animation graph", whose nodes are written in Rust / Lua (NB: or there is a standard behaviour graph format developed by Khronos)
Lua or Python? Maybe Rust makes it easier than C++ to embed a Python interpreter? But there is still the perf problem

For Launchpad and Timeline, the child scenes should never be merged into a single shader because we want to efficiently switch between scenes at runtime.

To integrate Tauri and a backend rendering, check out Graphite who do exactly this: https://github.com/GraphiteEditor/Graphite/pull/2362/files

We can add sub-apps to our Bevy app. And custom Schedules

shortcut to toggle off ui when performing, to improve performance

UV deformation is a very fundamental concept, and even across modules we need to take that into account. For example if we go Image->JFA->Circular Inversion. The JFA needs to be aware of the Circular Inversion so that it bakes a Texture at the right UVs. Otherwise if it bakes with default UVs, most of them will end up outside of the viewport after the Circular Inversion.

Let nodes specify that they don't care about the color space / alpha space, or that they accept 2 color spaces for example (sRGB or LinearRGB for example)

Modules should not necessarily be tied to a render target

For UV->UV nodes, bake the transform in a texture to pass to previous nodes / modules. This will help propagate the transformation across caching passes. And for RGB split / blur / chromabb ? Request the children the render slightly bigger so that we can sample all the parts that we are interested in ? Maybe we could also reuse this deformation map to affect our gizmos in the UI as well ?

Each module should be explicit about how its texture should be sampled (nearest vs linear)

Playlist scene, to make it very easy to go next (even easier than Launchpad). This is nice to make a show very easy to operate by someone who doesn't know anything. E.g. going next on each music.

How to show only compatible nodes when dragging ? It's tricky because UV->UV could be of any type, we need to check what node comes before them (maybe we hardcode a rule for them ? I think this might be the only special case)

Nodes / Scenes need to be able to have a Color Space as a parameter: for example Blur, by default wants to use Oklab_PremultipliedA, but users should have the artistic control to use whichever color space / blend mode they want (maybe not let them choose alpha though? Or at least separately, because they will not care most of the time). Its kinda easy to do for a scene defined in Rust. But what about a .clbnode node? All the blend modes (Normal, Add, etc.) would have different results based on the color space (but maybe it should be different nodes ? but that's gonna be a ton of nodes! Or maybe no-one cares and we just expose the blend modes that make sense (e.g. no-one cares about adding HSL components (thought that would be interesting ? Maybe what's really interesting is some HSL based blend mode, but giving HSL option on all blend modes is too much?))). Also Color Ramp really needs to be able to choose its blend mode (it should be a compute shader that generates the color ramp texture, and we could use any of our Transition scenes / nodes to blend between colors)
On the Color Ramp node, the Transition parameter can be a pin on the node ! (and by default uses a dropdown in the inspector to choose which Transition scene to use) (though the pin is not really that useful, and maybe more confusing if anything. Advanced users can always create a separate Transition Scene somewhere, and then use it in the dropdown)
"Draw Image N Times" node (which will be replaced by "Place on Points" node) also needs to have a Blend Mode as input (via a dropdown preferably) (When rendering tons of quads, using a custom blend mode shader for each will be costly compared to native opengl blending. Maybe if users selected a mode that can be achieved by opengl blending, then do that. Most of the time it will be case, and will save a lot of performance.) Also for e.g. Timeline, it could fall back to native texture blending (which will require it to ask a Texture and not an Image Function from its inputs. This should be doable: we will return the Texture if it's already cached, and if not we will render the image function to a texture then pass that (in the right color space of course))

Small preview on each node, at least for the nodes who cached their value? And for CPU nodes it's easy too (they might cache their values too most of the time, e.g. a long number processing pipeline (and they could show just the current number, or a graph of all the previous values, like TouchDesigner))

NB: in terms of dependencies, [[Damp]] we will need to re-run as long as it hasn't reached it's target value

The [[Damp]] node should have params to allow for overshoot (bouncing around target value and slowly converging): we can do it with these differential equations : [# Giving Personality to Procedural Animations using Math](https://youtu.be/KPoeNZZ6H4s) (nb: we want it to only depend on value of previous frame, to be able to change target value mid-animation and properly adapt with no jumps)
NB: actually we could also implement damping on the GPU side, on a whole image at a time (but would it look good? each pixel would just oscillate on its own. It better if e.g. we want a disk to change radius, to have the anim on the cpu for the radius param, it will make the radius bounce, instead of each pixel that was black and then white oscillating on its own)
Using Damp on a midi input is nice, to smooth out the movements of the human operator (or even to make a button press turn into a smooth animation)

Since the UI will only be able to control the backend by sending Commands, Coollab will finally be perfectly scriptable / pluginnable, we just need to expose those same commands (to Websocket, Lua, Wasm, etc.) (No, for a proper integration of a plugin it also needs to modify the UI / add its own parts of the UI)

Jfa devrait être une conversion implicite Image->Shape
A module (e.g. JFA) should be able to request it's input module to be any function, not only an image (in the case of JFA we need a UV->Float as input (and we output a UV->SignedDistance))

Exporting a Video is also an Output Config, with "infinite framerate" (render as fast as possible)

Converting a texture between color & alpha spaces can be done with a compute shader instead of fragment (as well as quite a few other operations? E.g. applying a Color->Color effect (but what if that effect has one of its params controlled by a Shape that needs access to ddx / ddy to compute its image properly. Either we cache the Shape in a texture, or we just merge the Shape and the Color->Color in a single fragment shader. Since this is complicated to check, maybe just use Fragment shader always when dealing with graph nodes)) What is faster? Compute or Fragment? In Compute it's nice because we don't need to have UVs a use a texture sampler, we can just access each pixel directly without interpolation

Particle simulation should use a Fixed Update (not be tied to screen refresh rate like in Coollab 1.0) And game of life too (we want a slow update, like once every second (controllable as a parameter on the node)).
And also some nodes like Damp need to use fixed update. I guess nodes need to declare how they want to update? Only when we need to rerender, or constantly in parallel of the render loop

Les color spaces devraient aussi être définis par des fichiers de "node", pour que les gens puissent rajouter leurs propres color spaces (nb: il faut ensuite pouvoir les utiliser dans un node (`Oklab main(UV uv)` de manière seamless, mais en vrai ça se fait de juste lookup dans notre base de color spaces quand on voit "Oklab" ou autre terme qu'on connaît pas)). Ensuite ces color spaces peuvent automatiquement être utilisés en tant que blend mode par exemple (ou blend mode du Color Ramp).
Un fichier de Color Space doit définir 1 ou plusieurs conversions entre ton Color Space et un autre (au moins XYZ dans la plupart des cas) Ensuite on parse tous ces fichiers et on génère un graphe pour trouver le chemin le plus court entre deux color spaces et faire les conversions automatiques. Faut la conversion à la fois GPU (wgsl) et CPU (Lua)
Some color spaces like HSL need to define a custom Lerp function (and Distance function). (Basically whenever the vec3 is not a normal euclidean vec3, when the color space is curved, e.g. HSL)

Implicit conversions too should be defined by nodes ? And default functions ? For example using JFA for Mask to Shape

Node format: sometimes it's clear whether on node file should declare it's inputs in the main function args, or as an INPUT. It's clear for an Image Blend that needs Images as input:
```glsl
INPUT UV->sRGB_StraightA 'Image 1';
INPUT UV->sRGB_StraightA 'Image 2';

sRGB_StraightA main(UV uv)
{
	// ...
}
```
The node defines a new Image, and so this is the signature of the main function.
BUT what about a Color Modifier? Does it define a "Color" function or "Color Modifier" function?
```glsl
sRGB main(sRGB color) {}
```
or 
```glsl
INPUT sRGB 'color';
sRGB main() {}
```
Realistically it's always gonna be used as a Color Modifier. The bigger question is: how easy will it be for us to query "all nodes that are color modifiers", or "all nodes that are image blend modes". In the more complex case of blend modes, we *must* use INPUT, so this should be the default all the time? And decorate it with `MAIN_INPUT` so we know (it's better that just hardcoding a fixed number of main inputs based on the category).

So a Color Transition would be
```glsl
MAIN_INPUT sRGB 'Color 1';
MAIN_INPUT sRGB 'Color 2';
MAIN_INPUT float 'Percentage';

sRGB main() {}
```
and an Image Transition:
```glsl
MAIN_INPUT UV->sRGB 'Image 1';
MAIN_INPUT UV->sRGB 'Image 2';
MAIN_INPUT float 'Percentage';

sRGB main(UV uv) {}
```
that's nice, very consistent. The signature of the "main" function exclusively defines the type of object we are creating (Color, Image, Number, Curve, etc) (and the name of its args doesn't matter because they will never be shown in the UI, only main inputs are shown)
What about UV->UV nodes?
```glsl
MAIN_INPUT UV '2D Object';

UV main() {}
```
Or maybe they register separately that fact that they modify the UV map? Since this is something for which we want very special treatment anyways

The UV map could be a texture, or a wgsl function (for cases where we will need the function outside of the render target bounds, e.g. to distort a curve)

Modules should declare if they depend on UV (or camera 3D) or not (e.g. a solid color doesn't depend on UV, nor do CPU nodes)

Maybe make a 2D Scene Graph that has only 2D Camera, and a 3D Scene Graph that has only 3D camera? This would make it a lot less confusing than having to manually switch between camera modes. Also allows 3D Scene to have default setup (lights config, etc)

For conversions that need explicit params (Curve to Shape, Image to Shape (needs to choose how to grab a Mask from the Image)), insert an explicit node in the visual graph, to let users know that a tricky conversion is happening and they can customize it. Also nice for Image to Greyscale, we will use Luminance by default, but it makes it obvious to users that they can use something else (hue, saturation, etc.)

Bake SDF of curves in a texture, because it's expensive.
Maybe the cheapest way to compute the SDF of a curve is to generate a mesh for the curve, rasterize it, then run JFA. 

A Point Set is a function int->Pos2D? But it should also declare a size?
The size of a point set should available on the CPU ? (Lua code) In order to be able to dispatch the right number of compute invocations for example, or create a buffer of the right size.

So Point Sets need to expose two functions ? (main() and size()) Just like 3D Renderers who need to expose an image() and depth(), or 3D SDFs who need sdf() and material(). And Patterns too (they output center(), id(), uv() etc.). Maybe an ~~@main~~ @output decorator above each function that needs to be exposed as an output of the node. And also choose which language they are written in (`@output(lua)` and `@output(wgsl)`) so that oscillators who need to have both cpu and gpu implementations can fit in the same scheme. Should these functions be displayed as two separate pins? Or it's just 2 methods on the same struct ? I think it should always be just 1 pin (true for sdf+material, for image+depth, for point_set+size (we can always create a "Get Size" node in the rare case we need it)) Since we need to pass both info to the next node, it's better if they are grouped in a single pin.
If we start having several functions in one object, we can't declare them as `int->Pos2D 'Point Set'` anymore, we need a custom name to make it easier to declare them `PointSet 'Point Set'` And maybe if someone really just needs a `int->Pos2D 'Point Set'` (or a `Pos3D->SignedDistance`) then they declare just that, and we can still plug in a PointSet and we will give to the node just the relevant function it asked for. It's very important for SDFs, because most nodes don't care about the material (e.g. all "Shape 3D" and "Shape 3D Modifier", only the blend modes and the renderers care) (How to do custom materials depending on the renderer ? Eg the volumetric cloud renderer doesn't need the same material as the classic pbr renderer). "SDF" should be just the sdf, and "SDF&Material" should be both? I think so

When calling the size() function (implemented in lua) inside wgsl code, we will have to detect that and generate another size() function valid in wgsl (that reads the value send from cpu) It's gonna be tricky because all CPU->GPU dependencies are not declare in the INPUT pins anymore, some come from inside the code

The Size input of a point set will be a CPU-only pin, we will have to make that clear in the nodes graph

Should Point Sets have a Position only, or other attributes (Rotation, Scale, etc.)? Maybe Point Sets and Particles are just the same thing? The difference is that Point Set is stateless and Particles are stateful. So particles must use buffers, where Point Sets are expressed as function. But the two can interoperate very easily ! (Point Set -> Particle conversion)

Maybe Point Set nodes know how to generate several attributes, and we will only call the function / put in buffers if subsequent nodes need them. For example "Points on Curve" can easily generate a rotation that matches the normal of the curve, and if the "Image on Points" node that follows queries the rotation then we can use the function.
I think point sets should always have full transform (TRS), and then other properties can be generated by the user via the index or position (e.g. Color by sampling a Color Ramp based on the Normalized Index)

Infinite Point Sets? It's quite niche (point in a lines, etc) Good for infinite chaser effects but most effects need to 

Point set: manual list of N points (e.g. duplicating lanterns for Chinese temple in 24h mapping)

'Over' is not a good name for the blend mode

The Shape blend modes: there should only be join / intersect / difference, and then the variants (beads, slope, stairs, etc.) should just be a dropdown inside the Join node

Fluid SIm: spawn smoke from any image / shape
Boids can spawn smoke at they go (since they are just an image)

In Simulation nodes, need debug preview of all the buffers (download them asynchronously, and show them, it's okay if we don't get it every frame, don't slow rendering to wait for download) (also add a pause button to be able to read values properly)

wgpu is great to make sure custom nodes can't exploit sevecurity vulnaribilities of gpu APIs

"Dropdown pin", to pass a node by selecting it in the dropdown instead of a actually creating it in the graph and plugging it into the pin
E.g. in a Layer node, we need to choose how to blend two layers. This should be done by receiving a Node, but it is ugly to have to plug in a Blend Mode node, it would be more intuitive to have a dropdown with all the blend modes available. This dropdown would then implicitly generate a node and pass it to the Layer node. This way each time we add a new BlendMode node it will also be available here in the dropdown. And if users create custom nodes (in glsl, or by creating a node group) they could define their own funky blend modes if they want to.
We could also use it in the Color Ramp for example, to choose how to blend colors (instead of just hardcoding the Light and Paint modes)

## Rework the OUTPUT mechanism

- [ ] Pb: sometimes it doesn't work and requires going through an Input Number node first
- [ ] Pb: sometimes people want to use the OUTPUT in a node that comes after and not before
- [ ] Pb: it gets visually cluttered to have links going backwards, especially with the current way the curves bend

For loops : maybe we don't have loops, but filter / map / reduce instead ? e.g. we could have a list of Position2D, and when we plug it in the Center of a Disk we get a list of Shapes. Then a list of shapes can be implicitly converted to a shape by unioning all of them. We can also do it explicitly if we want another blending mode. We could have nodes that generate e.g. a list of numbers, and then plug it in the radius of a Circle to generate several concentric circles.

MAYBE WE GET RID OF IT ALTOGETHER?
Because it's complicated anyways, and not the kind of workflow I want for Coollab. We should design custom solutions for each "loop" use-case: eg Tiling Patterns for grid/repeat, Point Sets for instanciating an object several times, etc. That's also how we render particles properly! By using them in an Instance node! (NB: careful about performance! Joining a shape N times will hurt if we have 1000s of particles. We will definitely need some spatial partitionning)

## L-Systems

We can generate meshes from them, [and SDF](https://www.instagram.com/p/Crg7TtDOBiF/)
We need nodes to create and modify L-Systems, before they are sent to a renderer to convert to mesh / sdf

##

Render Graph is not a great name because its nodes can also represent Compute operations (both on GPU and CPU)

## Scenes

Save Scenes as a separate files, to import in several projects
Import scene file either as copy or reference

##

Color Ramp: make the pos and color of each mark controlled via the graph (need to implement variable number of pins)

Allow nodes to define custom UI? On top of their wgsl and lua code, add some html+css code? For example the Color Gradient needs a very specific UI, and it would be neat if we don't have to hardcode it inside Coollab.

Have a clearly dedicated place to define all Default Functions, Implicit Conversions and Renderers, Color Spaces etc. And make them all customisable by users

Declare several shader passes in a single node (e.g. fluid sim). Some only run on init, some every frame, some on a fixed schedule

Some nodes should just be able to inject something manually in the render graph (e.g. Video node adding a "Video" render node (and then it's up to the Runtime to interpret it?))

In the "Interpolation" dropdown (eg for Color Ramp), the color spaces should be sorted alphabetically (with a few pinned at the top)

We need Trigger events, to e.g. spawn a puff of smoke in the fluid sim
That might be in a completely different graph than compositing, which is declarative

Text rendering is one thing, but text effects is a whole other layer

Use [Vello](https://github.com/linebender/vello) to render SVGs

Instead of hardcoding audio buffers available on the gpu, Spectrum will be a node with just a CPU implem and no GPU, and then the implicit conversion will put it in a buffer and send it to the GPU if necessary (nb: need to avoid the overhead of thinking that the CPU implem is a function, when it's actually a buffer already ready to use. Or maybe we ignore that and resample as we see fit?)

Need a no-op node (Null in TouchDesigner)

We can expose a raw Feedback Loop primitive, and then build more specific effects on top of it (and save it as a Post-Process scene and reuse it!!!!) So users can just apply a Trail effect on top of their layer stack and it just works!

En + des VJ, on peut aussi target le motion design si on a une timeline et des keyframes

Graph Scenes should be able to have any kinds of inputs (Images, Shapes, Numbers, etc.) just like nodes. They are a proper Node Group, a way to define new nodes via a graph. And can be saved, shared, reused etc.
The Timeline and Launchpad scenes though always define an Image scene (and use only Image scenes (Generators, Post-Process, Blend Modes and Transitions))
You can e.g. create a "Curve Blend" scene (e.g. by drawing segments to join corresponding points on the two curves (C1(0.3) with C2(0.3) etc.)).
![[Pasted image 20251123095228.png]]
And then that node should automatically show up in the nodes menu, in the right category (so we should auto-determine category based on signature? (Is it a problem for Noise vs Gradient categories for example?, they use the same signatures. Maybe you can overwrite the default category (and you can also tell it to go in your custom category))).
And also save your scene on your system so it's available in all your projects.
We need to standardize signature names (Image, Shape, etc.) to show them in the dropdown to select the inputs of the scene (what about color spaces of images? Users in graph scenes shouldn't need to care, only text-based nodes care. In graph, if you really want to, you can always extract a specific component in a specific color space with the right node (Maybe text nodes could do the same? Though they often care about color space so might as well request it right away instead of converting internally))

Check out EmberGen for fluid sim

Should the simplified layer UI only allow Image based effects? Or the two in the same graph:![[Pasted image 20251123100338.png]]
i.e. it looks like layers at first, and you can seamlessly move to a graph
Also it solves the issue with nodes where it's annoying to add a background!
Main pins top to bottom, and auxiliary pins left to right? (Blend modes implicit between layers)

Warning when a node does not have a Mask param? To make sure we don't forget to add one when developing a node

Explicit Camera2D layer? So that you can put effects after it if you want some effect in screen space, unaffected by camera (e.g. Chromatic Aberration)

[[MIDI button toggle]] should be local to a [[Scene]] (i.e. if a scene is not active, pressing the button should have no effect on its state and what it will look like when activated) Instead of hardcoding the toggle behaviour in the engine, we can make a [[Toggle node]] in [[Lua]], whose value (0 or 1) flips whenever the previous input value was < 0.5 et the current is > 0.5 (or when an [[Event - Scripting graph.canvas]] is triggered, but we don't support events yet)