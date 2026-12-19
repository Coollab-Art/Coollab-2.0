### Final rush

- blog article
- fix the PR? Some meshes don't render properly after decompression?
- take notes about all the next steps?
- many small fixes ?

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

- Make a dedicated node for [[Shadow Map]] generation, the way [[HirAllInOneMeshPass]] now covers the G-buffer ?
	- Narrowed: a depth-only pass (depth attachment, no color target) is expressible on [[HirAllInOneMeshPass]] as it stands - see `143-Geometry Pass Everywhere.md`. So the open question is only whether a dedicated node earns its place over configuring one, not whether it can be built.
- What does LoadModel output ? Several pins with Vertex Buffer, Index Buffer etc ? Or just one Mesh struct ? What about files that have several meshes, each with a different material ? What about materials in general ?
- Maybe a Model File is like ISF : we generate an IrGraph from it, because the structure of the file will dictate the structure of the irgraph : how many render passes, etc. (And if we ever want hot loading of models at runtime, either we do a special node that does that and then inserts it into the irgraph for the 3D scene, or we just tell people to preload all their models and then enable/disable them, or something else, anyways that use case is not very important i don't think)
- **About 20 model tests render a blank frame and their refs say so** - every `refs/*-model-*.png` at ~549 bytes is an all-white image. The quantization fix cleared `duck`, `avocado` and `lantern`; the rest are unrelated missing features, and the filenames name them: skinning (`simple_skin`, `recursive_skeletons`), instancing (`simple_instancing`), cameras (`cameras`, `multiple_scenes`), visibility (`cube_visibility`, `light_visibility`), primitive modes (`mesh_primitive_modes`, `primitive_mode_normals_test`). Each is a green test proving nothing until the feature exists. Grep by ref file size to get the current list.
- Whatever LoadModel outputs has to be **bakeable into the project file**, because the [[Player]] can never call [[Assimp]] : it's C++ and only builds for wasm through emscripten, so it can't link into the `wasm32-unknown-unknown` target a wgpu/winit web build uses. Import happens in the editor, the player replays baked `MeshData`. That also sidesteps the 223ms-per-import cost at playback.
- When loading two models, how do we join them together into one scene ? Both renderings need to share a color buffer and a depth buffer. What about transparents? How to order them across different models ? Maybe `HirScene` needs to be given all the models at once ?

### Performance

- **Rendering a model costs far more than importing it, and it isn't the pixels.** The old `--benchmark` (now `cargo bench -p tests`) on `flight_helmet`: 223ms to import 47 MB through [[Assimp]], then **13 s** to render a single 128x96 frame. `mosquito_in_amber` 11.5s, `antique_camera` 3.4s, against ~45ms for `triangle`. So the cost tracks the model's mesh/material count, not its file size and not the render size - it's building a pipeline and compiling its shaders per pass.
	- Which suggests the lever is fewer/cheaper pipelines rather than faster import: can passes sharing a material variant share a pipeline? Is anything recompiling WGSL that a [[Caching]] layer could keep? See [[Benchmarking]].
	- This is what makes `model_tests/_extras*` add ~4 minutes to the test suite, and it will hit any user opening a many-material model, not just tests.
	- It gets worse than linear at the top end: upstream's `NodePerformanceTest` (a deliberate high-node-count glTF, not kept in the suite - too slow to ever be worth running) burned 13+ minutes of CPU and 1.4 GB resident without producing one 128x96 frame. Re-download it from [glTF-Sample-Assets](https://github.com/KhronosGroup/glTF-Sample-Assets) if a fix needs something to measure against.

### Use cases

- I'd like to take some [[Text]], [[Extrude]] it into a 3d object, and then radius the corners so the face of the letter is rounded into the sides, kinda like a bubble effect.
### TODOs
- How do we handle coordinate conventions ? Some meshes will be Z-up, other Y-up, and left vs right handed
### Rendering and model loading issues - TODOs
- Fix unsupported image formats in models: Tests like `assimp_duck` fail at `DecodeImage` because they use formats like `.tga` that Coollab doesn't currently support.
	- **Solution:** Enable additional format feature flags (e.g. `tga`, `bmp`) in the `image` crate backend, or add decoders for missing formats.
- Remove the PRE_TRANSFORM_VERTICES assimp flag and compute the position ourselves (each mesh has a transform matrix relative to its parent in the scene) so that we can support animations properly
- Different formats use different axis for the "up" direction. Assimp is supposed to take care of that but it doesn't seem to work at the moment (see: wuson test)
- Models are slow in every phase, from the profiling pass's baseline (release, RTX 2060; [[Benchmarking]]): a still model's steady frame costs up to 3.5 ms with no GPU work (iridescence spheres; virtual_city 0.8 ms) since the keys kept across pulls (`244-Keys Kept Across Pulls.md`), its first frame up to 1.2 s (sponza; 0.4-0.8 s for the other big glTF), its compile up to 3.2 s (primitive_mode_normals_test; metal_rough_spheres 2.1 s). The iridescence model expands to ~4,500 ops (1,710 render-pass writes and 348 uniform-buffer uploads in its first frame).
	- What the iridescence spheres' 3.5 ms steady frame still spends is not keying: profile it (samply on `iridescence_metallic_spheres`, `guidelines/profiling.md`).
	- Two fixes, which add up: a far more compact expansion - one op drawing all the primitives of a mesh or a scene from a buffer of draws (instancing, one pass per light setup), materials and textures as data the op reads rather than an op chain each - which also cuts compile time and the first frame's pipelines. To fix together with the overall improvements to the 3D renderer.
- The G-buffer writes about 46 bytes per sample (one target per thing it holds, `259-Typed Data Textures.md`), over WebGPU's default `maxColorAttachmentBytesPerSample` of 32 (it was 36 before the split): the browser build cannot run the deferred renderer until its targets are packed (a Bundle's layout chosen by the compiler) or the limit is raised where the device allows it.
- **A 3D model is all runtime data** (decided in the slots plan, not built; today `HirScene` parses the whole model while compiling, `parse_model`, baking its data into the executable): a Table of meshes plus their materials, read by a runtime loader op keyed by the file's version and hot-reloaded like an image. Re-exporting a model never recompiles, not even when it adds UVs or a mesh. Rendering it needs one generic pipeline:
	- a canonical vertex format (position, normal, uv0, tangent, colour), the loader generating what the file lacks: flat normals, MikkTSpace tangents, white colour (the neutral multiplier of the base colour), UVs at 0. Every mesh then has the same columns, so a compile reading a mesh's schema (the particles' Spawn on Mesh) sees a static one; a table-wide Bool per generated column (`has_vertex_colors`, `has_uvs`) says which ones the file really had, as runtime data. The format is a contract defined in one place, read by the loader and every compile reading a mesh schema, never restated: adding a column (uv1, skinning weights) changes them all
	- fixed material slots, glTF's metallic-roughness (base colour, normal, metallic-roughness, emissive, occlusion), each defaulting to a 1x1 neutral texture, one bind group per material
	- material features (normal map present, alpha mode) as per-draw uniform flags
	- a loop over the mesh Table instead of code generated per mesh
	- Its costs: memory for the generated attributes; the uber-shader's register pressure (specialised by WGSL `override` constants only once a profile asks); a second vertex path once skinning and morph targets arrive; exotic materials (clearcoat, sheen) waiting for slots to be added
	- => NO, a pipeline built per model from its schema (vertex layouts, material features) read at compile time: a re-export adding an attribute recompiles, and the schema is read twice
	- A mesh is a Bundle of Tables (`{vertices, triangles}`: the triangles have their own row count, so a mesh is not one flat table)
