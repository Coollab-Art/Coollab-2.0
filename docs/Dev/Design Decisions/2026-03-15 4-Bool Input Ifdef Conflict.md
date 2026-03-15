# Bool Input #ifdef Conflict

## Problem

When an ISF shader has a bool INPUT named e.g. `MOTIONBLUR`, and the shader code also contains `#ifdef MOTIONBLUR` (because the original Shadertoy shader used `#define` to toggle features), `apply_bool_replacements()` turns it into `#ifdef (MOTIONBLUR != 0u)` which is invalid GLSL.

## Alternatives Considered

### 1. Convert `#ifdef` to runtime `if` blocks (rejected)

Would convert `#ifdef MOTIONBLUR` into `if (MOTIONBLUR) {` before the bool replacement runs, making the feature actually toggleable at runtime.

- Pro: the bool INPUT would actually control the `#ifdef` block
- Con: more complex (nesting stack, `#else`/`#endif` tracking, edge cases with global-scope `#ifdef`)
- Con: `#ifdef` for bool inputs is not part of the official ISF spec, so we shouldn't have to support it

### 2. Skip bool replacement on preprocessor lines (chosen)

`apply_bool_replacements()` processes code line-by-line and skips lines starting with `#`.

- Pro: minimal change, trivial to understand
