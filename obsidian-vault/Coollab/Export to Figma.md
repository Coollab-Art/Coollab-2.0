Figma shipped a shader feature at Config 2026. Could we export Coollab effects into Figma, as shaders or via a [[Plugin]]? Research below, nothing decided.

## What a Figma shader is

- Two flavors, both WebGPU-rendered, both single-shader and per-layer:
	- **Shader fill** - replaces a layer's fill with a procedural pattern
	- **Shader effect** - takes the layer's current rasterized pixels as input and transforms them (grain, distortion, halftone, ...)
- No multi-pass graph, no intermediate render targets, no compute. This is the main mismatch with Coollab: a Coollab effect is an op sequence ([[IrGraph and OpList]]), not one fragment shader
- Gated to Full seats on paid plans, open beta since 2026-06-24
- [Use shaders in designs](https://help.figma.com/hc/en-us/articles/41175721167767-Use-shaders-in-designs) - [Config 2026 recap](https://www.figma.com/blog/config-2026-recap/) - [Figma Rendering: Powered by WebGPU](https://www.figma.com/blog/figma-rendering-powered-by-webgpu/)

## Can we author our own?

- The sanctioned authoring path is *prompt the Figma agent and it writes the shader*. Found no documented "paste your GLSL/WGSL here" editor
- Plugin API (v1 update 127) exposes `figma.listAvailableShaders()`, `figma.importShaderById()`, and `ShaderPaint` / `ShaderEffect` as `{type: 'SHADER'}` members of the Paint / Effect unions. Discover, import, apply - no `createShader(source)` found
- **Open question**: does `ShaderPaint` carry readable/writable source, or only an id? The whole idea hinges on this - confirm in the API reference before investing anything
- The community plugin [GL Shader Studio](https://github.com/isandrocks/ShaderStudio) is the tell: it runs GLSL in WebGL inside the plugin's own iframe and hands Figma the resulting image. It does not use Figma's shader system, presumably because it can't

## Running the runtime as wasm

- `wgpu` -> WebGPU in wasm is a real target, and the plugin UI iframe is a normal browser context, so the full [[Runtime]] could plausibly run there
- But whatever we render, we can only hand Figma **pixels** (an image fill, or a frame sequence). We'd be shipping a whole renderer to produce a PNG
- The wasm work is large and mostly serves other goals (the planned `player` app), not this

## Three options

- **Export a single-pass effect as shader source** - only works for the subset of Coollab graphs that are one pass, and only if raw-source injection exists. Highest value, most likely blocked
- **Plugin renders via wasm runtime -> image fill** - possible today, no Figma cooperation needed, but the output is baked
- **Native Coollab exports PNG, plugin just imports it** - cheap, gets ~90% of the previous option's user-visible value, but it's barely a "Figma shader" story, just an export button

Current read: only the third is worth doing today. The first two wait on facts we don't have (raw shader source in the plugin API) or on work we'd do anyway for other reasons (wasm runtime).
