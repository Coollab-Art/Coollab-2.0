Opt-in mechanism for letterboxing IMPORTED images in [[ISF]] shaders, instead of the default 1:1 UV sampling. Decision to keep the letterbox helper dead-coded for now in `73-IMPORTED Image Sampling.md`; this note tracks the design space for the opt-in if a real use case lands.

The helper lives in `src/packages/compiler/src/isf/compile.rs` as `add_texture_2d_letterboxed` (under `#[allow(dead_code)]`) and emits `_coollab_letterbox_uv_{name}` GLSL.

## Design sketches

- Per-IMPORTED metadata flag — e.g. `"IMPORTED": { "myImage": { "PATH": "foo.png", "LETTERBOX": true } }`. Minimal compiler change: dispatch to the letterboxed helper for that one slot. Extends the ISF metadata schema, which we'd want to keep close to VVISFKit's — open question on whether a non-spec key bothers cross-editor compatibility.
- Dedicated `OpLetterboxImage` operation wrapping a `LoadImage`. Composable like every other [[Runtime]] operation, no ISF metadata extension. One extra node in the graph per letterboxed image. Doesn't help shader authors who only write ISF — only useful when an editor / [[Linker]] wires it.
- Shader-side opt-in via an `IMG_LETTERBOX_NORM_PIXEL` macro alongside `IMG_NORM_PIXEL`. Keeps VVISFKit metadata parity. Shader authors who want letterboxing call the new macro explicitly. Cost: a parallel set of GLSL emitters and macro expansions in the compiler.

No shader currently asks for it. Defer until a real use case lands.
