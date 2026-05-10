# User-Defined Texture Functions

*2026 March 16*

## Problem

Some ISF shaders define their own `texture()` function as a convenience wrapper (e.g. `film_burn.fs` defines `vec4 texture(vec2 p)` that blends between two images). The compiler's `check_unexpanded_image_calls()` incorrectly flagged these as errors, treating the function definition `texture(vec2 p)` as if `vec2 p` were an unknown image name.

## Why this works without conflicting with GLSL's built-in `texture()`

The user's `texture(vec2)` and GLSL's built-in `texture(sampler2D, vec2)` coexist via GLSL function overloading (different signatures). The compiler's generated `_coollab_img_norm_pixel_*` helpers call the 2-arg built-in; user code calls the 1-arg user function. ISF shaders can't declare their own `sampler2D` uniforms, so there's no ambiguity.

## Solution

**Original approach (now superseded):** Detect user-defined function definitions for texture function names and skip those from the unexpanded-call check via `has_user_defined_function()`.

**Current approach:** `check_unexpanded_image_calls()` no longer checks `texture`/`texture2D` at all -- only ISF-specific functions (`IMG_NORM_PIXEL`, etc.) and `texture2DRect`. Direct texture calls are handled by sampler aliases + inline Y-flip (see `41-Sampler Alias and Inline Y-Flip.md`), which naturally allows user-defined texture functions since the validation doesn't flag them.

## Alternatives considered

### Rename the user's `texture()` function
Would avoid the conflict entirely by renaming both definition and call sites (e.g. to `_user_texture()`). Rejected because it adds complexity, could break shaders in subtle ways (e.g. if texture is called via macro), and the simpler approach of just skipping the check works correctly.

## Notes

- The `#define texture(...)` case is also handled correctly -- since we no longer validate `texture` calls at all, macro-redefined `texture` calls pass through without issue.
