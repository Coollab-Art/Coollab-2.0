## Pros and Cons

C++

- Can do efficient spout / syphon texture sharing
- And sharing textures between windows (output window!!!) (might become possible at some point in electron)
- smaller exe size ("important" for regular updates from the launcher)
- somewhat faster GPU execution
- easier to debug opengl
- no need to rewrite everything

Electron:
- faster development
- nicer UI
- powerful libs
- utf8

Clay:
- no need to implement complex layout and culling in imgui
- can integrate with existing imgui code

Tauri, Rust renderer and preview / output on a secondary non-web window
- Overlaying the second window on top of the web one will be tricky
  - But i can also not do it and live with the fact that there is no preview inside the main window
  - Or send a copy of the texture to web view for preview (should be fine if i pre-resize it so it's not too big), and add an option to disable this in "live mode" to improve performance (btw do a "performance" menu, where we can disable several things: preview (quite big impact), the rest of the ui (modest impact), node graph (might be quite big) etc. (could be nice if we could show actual measured performance in real time of each part of the app (but in web might not be possible)))

---

Web Renderer:
- text
- images / gifs / videos from urls
- need to send texture from Rust to Web only when using Spout, instead of every frame if using Rust renderer
- very easy to export to web

C++ / Rust renderer:

---
Tauri:
- easier native plugins
- smaller executables
- MAKES ME HAPPY

Electron:
- offscreen rendering and texture sharing, for Spout / Syphon

## Bob

how to camera controls and widgets (button to move a point, 3D gizmo, and also the floating buttons (maximise, reset camera etc.)) on the preview window if its a hack hidden window from rust.

Maybe we really need to copy the image to the webpage for the preview. It should be fine, it will only be in a part of the screen so not too big, and I mean twitch streams videos realtime over the internet, i can send one image from gpu to cpu. And the output window will have max performance still

don't rewrite big components in rust until i learn the language properly. Make simple / small things first, or tests

use bevy as a backend. They use wgpu by default, code is in wgsl, but they also support glsl apparently (they handle the transpilation for me ? 💖🥺) EDIT: it's wgpu doing all of it, so I could use wgpu only
## Use Bevy?

=> if yes, check this guide to enable fast compiles https://bevy.org/learn/quick-start/getting-started/setup/#enable-fast-compiles-optional
- ❌ Huge dependency, very slow first compile (30 minutes ???), takes lots of space on disk (8Gb ???)
- ❌ Will make my exe quite big i think ?
- ❌ I don't really need an ecs system
- ❌ Doesn't really simplify GPU primitives (exposes raw wgpu)
- ❌ Harder to get lowel level control (window creation, adapter and surface configuration, custom update schedule)
- ✅ Resource system is very nice to easily share global objects (node library, etc.)
- ✅ The schedule api is a bit neat
- ✅ Automatically multithreaded, each system updates in parallel when possible
- ✅ They got a text renderer!
- ✅ And bloom!
- ✅ Will make it easy when I will want to integrate meshes
- ✅ They got cameras
- ✅ Using an existing and popular engine means I can easily find implementations for many techniques like JFA, Gaussian SPlats, etc. which will be more or less drop-in

## wgpu or Vulkan?

## Training app ideas

Game of life (compute shader) with a nice renderer / a few renderers, and then extend to my whole Somulation system
-> or just render rounded corners based on the neighbours
-> use Jump Flooding to generate distance field for rendering (we can also use JFA to generate SDF from text!!! no need to use msdf! or use it to extract distance from silhouette of a person on webcam, and then use that distance field to collide with fluid sim!!!)
-> trail / feedback effects?
-> kinect point cloud input
-> trail by generating a mesh with the last N positions ? allows to taper end of the trail etc

most of the time a grid where 1 cell = 1 pixel is what we want (eg fluid sim, its the perfect size so we don't see the underlying grid (but is it too much ? paveldogreat seems to have a "quality" param set to 128, what is it? maybe the number of steps in the iterative solver (eg gauss-seidel)))

nodes could have several steps (collapsed by default): eg fluid solver is diffusion + advection + clearing divergence + optional steps, explosion particle initializer sets both pos, velocity and lifetime, etc.

click to spawn "drop" particles (cf my vj show), custom rendering by choosing the mesh

gaussian splat with babylon.js, and then standard particle effects on top of it

webgl fluid sim 😻 (we can add external forces in the navier stockes equations ! and apply all the existing particle forces)

chaos equations

gravity sim

## UI Framework

What are my biggest needs? (ignore the bullshit and small wins)
- Speed of development / enjoyable to use (hot reloading necessary?)
- Complex layouts, but the UI can be 'austère' (no real need to CSS animations, drop shadows, etc.)
- Support complexity, as Coollab will be a complex app
- Ease for nodes to specify custom UI?
- Enough perfs for node graphs with a few 100s of nodes
- Integrate live preview of the visuals with near zero cost (no full copy of the image)
- Need to be flexible, ease of creating custom widgets / layout to support whatever I could need (gizmos on the canvas, curve editors, gradient editors (how to easily send the texture to it?), etc.)
- Good integration with our rendering backend (wgpu) to seamlessly use its textures

What I do NOT really care about:
- size of the exe
- time to open

## Image loading in scrollable lists (e.g. nodes menu thumbnails)

Research from 2026-03-23: neither Iced nor Dioxus-Blitz does lazy image loading out of the box.
- **Iced**: `Scrollable` lays out and renders all children. All `image::Handle`s are created and decoded upfront. Roadmap "Primitive / Event culling" only skips *drawing* off-screen widgets - images are still decoded and held in memory.
- **Dioxus-Blitz**: Blitz is its own layout engine, not a browser. Doesn't get browser-level optimizations for free. Same situation as Iced.
- **Dioxus Desktop (webview)**: Would get `loading="lazy"` for free since it runs in a real browser engine.
- Browsers also load eagerly without `loading="lazy"` (introduced ~2019-2020) - which is why JS lazy-loading libraries (Intersection Observer, scroll listeners) were so popular.
- Blitz unlikely to support `loading="lazy"` soon - pre-alpha, focused on fundamentals (events, forms, basic CSS).

Options for the nodes menu, when we get there:

| Option | Effort | Benefit |
|---|---|---|
| Load everything | None | Fine if < ~200 thumbnails |
| DIY virtualization | ~50-100 lines | Only create widgets for visible items |
| Switch to webview renderer | Architecture change | Get all browser features for free |

DIY virtualization works the same in both: track scroll offset, compute visible range, render only those items with spacers above/below. Dioxus-Blitz has a slight edge due to its reactive model. Main risk: whether the framework reliably exposes scroll position?

## Notes for later (Blitz)

- Monitor Blitz CSS support matrix at https://blitz.is/status/css
- When 2D transform hit detection is fixed in Blitz, switch infinite canvas from manual offsets to CSS transform
- Investigate Blitz's form event completeness before building complex variable editors