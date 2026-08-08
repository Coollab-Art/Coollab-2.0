### Features

- [[Ambient Occlusion]]
- [[Reflections (3D)]]
- [[Animated 3D models]]

- [[Wireframe]] : requires to modify the index buffer to convert from listing triangles to listing edges, so we either need to manipulate mesh data on the CPU, or write a ComputeShader (which writes into a new buffer, preallocated at the right size (3* the number of triangles ? But this would duplicate some edges, so the CPU would have to compute the actual number. But then might as well do everything on the CPU. Or maybe we allocate the max size, and then the compute shader tells us how many was actually used ? But how to do edges de-duplication in parallel on the GPU?))

- [[Shadow Map]]

- [[Glow]]
  
- [[Decimate]] (turn a mesh into less polygons): either as an optim when the user loads too big of a mesh, or as a creative runtime effect, to gradually turn a mesh low-poly, and back. If it's a runtime effect we need to ensure it can run at 60 fps ([[Compute Shader]] ?)
- [[Nanite]]
- Creative effects :
	- [[Lua]] scripts that generates meshes ? Instead of having many IrNodes that generate a cube, sphere, cone, etc Or a [[Compute Shader]] ?
	- [[Procedural Mesh Generation]]
	- [[Spawn particles on mesh]]

- Cool mesh generation effect : https://youtu.be/XlhTCMyn8Vw

### Code

- Make a dedicated node for [[Shadow Map]] generation, the way [[DtnGeometryPass]] now covers the G-buffer ?
	- Narrowed: a depth-only pass (depth attachment, no color target) is expressible on [[DtnGeometryPass]] as it stands - see `143-Geometry Pass Everywhere.md`. So the open question is only whether a dedicated node earns its place over configuring one, not whether it can be built.
- What does LoadModel output ? Several pins with Vertex Buffer, Index Buffer etc ? Or just one Mesh struct ? What about files that have several meshes, each with a different material ? What about materials in general ?
- Maybe a Model File is like ISF : we generate an IrGraph from it, because the structure of the file will dictate the structure of the irgraph : how many render passes, etc. (And if we ever want hot loading of models at runtime, either we do a special node that does that and then inserts it into the irgraph for the 3D scene, or we just tell people to preload all their models and then enable/disable them, or something else, anyways that use case is not very important i don't think)
- When loading two models, how do we join them together into one scene ? Both renderings need to share a color buffer and a depth buffer. What about transparents? How to order them across different models ? Maybe the function that generates the IrGraph needs to be given all the models at once ?


- [[Skybox]] : `pbr_deferred/skybox_vertex.wgsl` and `skybox_fragment.wgsl` exist but `compile_renderer` never builds the pass. The old `compile_scene` registered `renderSkybox` (Bool) and `lighting` (Path) as variables nothing read; since a declaration now rides on the node that reads it (see [138-Variable Declarations on Nodes](../../post-mortems/138-Variable%20Declarations%20on%20Nodes.md)), an unread variable cannot be declared at all - so the 9 test configs overriding `renderSkybox` fail with "does not match any registered variable". Either drop those overrides (the knob controls nothing today) or implement the pass so the variable is genuinely consumed. Left as-is for now, it's work in progress.

### Use cases

- I'd like to take some [[Text]], [[Extrude]] it into a 3d object, and then radius the corners so the face of the letter is rounded into the sides, kinda like a bubble effect.
### TODOs
- How do we handle coordinate conventions ? Some meshes will be Z-up, other Y-up, and left vs right handed