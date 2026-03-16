# User-Defined Texture Functions

## Problem

Some ISF shaders define their own `texture()` function as a convenience wrapper (e.g. `film_burn.fs` defines `vec4 texture(vec2 p)` that blends between two images). The compiler's `check_unexpanded_image_calls()` incorrectly flagged these as errors, treating the function definition `texture(vec2 p)` as if `vec2 p` were an unknown image name.

## Why this works without conflicting with GLSL's built-in `texture()`

The user's `texture(vec2)` and GLSL's built-in `texture(sampler2D, vec2)` coexist via GLSL function overloading (different signatures). The compiler's generated `_coollab_img_norm_pixel_*` helpers call the 2-arg built-in; user code calls the 1-arg user function. ISF shaders can't declare their own `sampler2D` uniforms, so there's no ambiguity.

## Solution

Detect user-defined function definitions for `TEXTURE_FUNCTIONS` names (`texture`, `texture2D`, `texture2DRect`) and skip those from the unexpanded-call check. Detection uses a simple heuristic: a function definition has a return type identifier before the function name (e.g. `vec4 texture(`), while a function call does not.

Only `TEXTURE_FUNCTIONS` can be user-defined. `ISF_IMAGE_FUNCTIONS` (IMG_NORM_PIXEL, etc.) are always checked — users can't legitimately define those.

## Alternatives considered

### Rename the user's `texture()` function
Would avoid the conflict entirely by renaming both definition and call sites (e.g. to `_user_texture()`). Rejected because it adds complexity, could break shaders in subtle ways (e.g. if texture is called via macro), and the simpler approach of just skipping the check works correctly.

## Notes

- The `#define texture(...)` case is also handled correctly by the heuristic (preceded by `define` which ends with a word char), which is desirable since macro-redefined `texture` calls are also legitimate user code.
