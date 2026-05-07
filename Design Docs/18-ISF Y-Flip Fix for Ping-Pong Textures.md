# ISF Y-Flip Fix for Ping-Pong Textures

*2026 March 6*

## Problem

Persistent buffer (ping-pong) ISF shaders flickered with alternating Y-flip every other frame. Observed in `game_of_life.fs` (uses `IMG_PIXEL` with `gl_FragCoord`) and the Multiframe shader from vidvox (uses `IMG_NORM_PIXEL` with `isf_FragNormCoord`).

## Root Cause

ISF shaders expect OpenGL coordinate conventions (Y=0 at bottom). We have a `gl_FragCoord` hack that flips Y for compatibility:

```glsl
#define gl_FragCoord vec4(gl_FragCoord.x, RENDERSIZE.y - gl_FragCoord.y, gl_FragCoord.zw)
```

This makes `gl_FragCoord` OpenGL-convention, but the sampling functions (`IMG_PIXEL`, `IMG_NORM_PIXEL`) were passing these flipped coordinates directly as wgpu texture UV (where Y=0 is at top). For feedback reads, the shader samples from the wrong Y position, creating an alternating Y-flip each frame.

## Key Insight: wgpu Clip Space is Y-Up (Like OpenGL)

wgpu/WebGPU NDC maps Y=-1 to the bottom and Y=1 to the top (matching OpenGL, unlike Vulkan). This means `isf_FragNormCoord = 0.5 * _isf_pos + vec2(0.5)` already produces correct OpenGL-convention coordinates without any flip. The vertex shader was never the problem.

The mismatch is only between OpenGL coordinates and wgpu *texture UV* (where Y=0 is at top). This conversion belongs in the sampling functions.

## Alternatives Considered

### 1. Per-texture Y-orientation tracking system

Each texture would know if it has Y-up or Y-down, and sampling functions would adapt. Rejected: overly complex generic system for a problem that only exists at the ISF/OpenGL compatibility boundary. Sampling functions are the right place to convert. Textures are always Y-down.

### 2. Flip Y in both vertex shader AND sampling functions (the plan we tried first)

Flip `isf_FragNormCoord` in the vertex shader (to make it wgpu-convention), then flip back in sampling. This created a double-flip that cancelled out, fixing `gl_FragCoord`-based shaders (game_of_life) but leaving `isf_FragNormCoord`-based shaders (Multiframe) broken. The double-flip made `isf_FragNormCoord` report wgpu-convention coordinates (Y=0 at top), which broke ISF shaders that do their own coordinate math (like the Multiframe grid layout).

### 3. Flip Y only in sampling functions (chosen)

The `isf_FragNormCoord` is already correct (wgpu clip space is Y-up like OpenGL). Only the sampling functions need to convert from OpenGL coords to wgpu texture UV.

## Solution

Three changes, all in `compile_isf.rs`:

1. **`IMG_NORM_PIXEL`**: Flip Y when sampling: `vec2(coord.x, 1.0 - coord.y)`
2. **`IMG_PIXEL`**: Flip Y when sampling: `vec2(coord.x, RENDERSIZE.y - coord.y) / RENDERSIZE`
3. **`load_image` in `image_library.rs`**: Remove `.flipv()` -- wgpu textures have Y=0 at top, matching image file convention. The Y conversion for ISF shaders is now handled entirely in the sampling functions.

The vertex shader `isf_FragNormCoord` was left unchanged (already correct).

## Why This Works

- **`isf_FragNormCoord`**: Already in OpenGL convention (Y=0 at bottom, Y=1 at top) because wgpu clip space is Y-up
- **`gl_FragCoord`** (after hack): In OpenGL convention (Y=0 at bottom)
- **Sampling functions**: Convert from OpenGL coords to wgpu texture UV (Y=0 at top) at the boundary
- **Imported images**: Loaded without `.flipv()` since image files and wgpu textures share the same convention (Y=0 at top)
- **Ping-pong feedback**: Shader computes in OpenGL coords, sampling flips to correct wgpu UV, output lands at wgpu pixel positions. The rendered texture has wgpu convention, and next frame's read flips correctly again. No accumulating Y-flip.
- **Output blit** (`blit.wgsl`): Already flips Y for screen display -- unchanged.
