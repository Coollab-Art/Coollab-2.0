# Unnamed UBO for ISF Inputs

*2026-03-07*

Supersedes "ISF Input Name Conflicts" (2026-03-06 3), which chose option C. We now use option B instead.

## Problem

ISF shaders that use input variables in global-scope initializers render all black:

```glsl
vec3 iResolution = vec3(RENDERSIZE, 1.0);
int CELL_SIZE = int(CELLSIZE);
```

Option C declared ISF inputs as global variables initialized in a `main()` wrapper. But GLSL global initializers execute before `main()`, so they see 0 instead of the UBO value.

## Alternatives considered

### A. `#define name (_coollab_ubo.name)` (original)

Scope-blind: replaces ALL occurrences including function parameter declarations like `float angle`, turning it into `float (_coollab_ubo.angle)`.

### B. Unnamed uniform block (chosen)

UBO members become global names directly, GLSL scoping handles shadowing naturally.
- Pro: Fixes the global initializer problem (uniforms are always available at global scope)
- Pro: Zero overhead, no `#define` or global variable copies
- Con: bools are stored as `uint` in the UBO, so they need a global `bool` variable initialized from the UBO field in the wrapper `main()`

### C. Global variables initialized in a `main()` wrapper (previous choice, reverted)

- Pro: Works for all types uniformly, including bools
- Con: Breaks global initializers that depend on inputs (the whole reason for this change)

### Decision

Chose **B**. Fixes the global initializer issue while keeping correct GLSL scoping.

## Implementation details

### Unnamed blocks for both UBOs

Both the main UBO and the per-pass RENDERSIZE UBO are unnamed. Members are directly accessible at global scope:

```glsl
layout (set = 0, binding = 0) uniform _coollab_UniformBufferObject {
    float CELLSIZE;
};
layout (set = 1, binding = 0) uniform _coollab_RenderSizeUBO {
    vec2 RENDERSIZE;
};
```

Built-in uniforms (`TIME`, `TIMEDELTA`, `FRAMEINDEX`, `DATE`) use their ISF names directly as UBO member names. No `#define` or `_isfbuiltin_` prefix needed.

### Bool handling

Bool ISF inputs are stored as `uint` in the UBO (GLSL UBOs can't reliably store `bool`). The UBO field is named `_coollab_bool_{name}` (prefixed to avoid collision with user code). A global `bool {name};` is declared in the shared preamble, and initialized in the wrapper `main()`: `{name} = (_coollab_bool_{name} != 0u);`. This runs before `split_global_initializers`'s initializations, so global initializers that reference bool inputs see the correct value.

Previously, text replacement (`replace_keyword`) was used instead (`warp` -> `(warp != 0u)`), but this broke when a bool name like `r` collided with struct field access like `srcPixel.r` (the `.` wasn't treated as a word boundary). The global variable approach eliminates text replacement entirely for bools.

We considered keeping `eval_uniform_in_glsl()` as a generic trait method vs adding `is_bool()` and hardcoding the replacement in the compiler. Chose `is_bool()` because only bools need special handling among ISF types (float, int, vec2, color, bool, image). If future types need similar treatment, we add methods then.

### naga workaround: splitting global initializers

naga 27.x has a "bug" where non-const GLSL global initializers that reference uniforms get their assignments dropped during GLSL->WGSL translation: it reads the uniform values but never stores the computed results into the private variables.

Workaround: `split_global_initializers()` scans user code at brace depth 0 for variable declarations with initializers (`type name = expr;`), splits them into bare declarations (`type name;`) at global scope and initializations (`name = expr;`) injected into the `main()` wrapper. Skips `const`, `layout`, `uniform`, `in`, `out`, `varying`, `struct`, `precision`, `void`, and preprocessor lines.

This also fixes potential issues with matrix varyings in global initializers: the initializer is moved into `main()` where the reconstructed matrix is already available. Ordering in `main()`: matrix reconstructions first, then global initializations, then `_isf_user_main()`.

### Comma-separated global declarations (2026-03-08)

GLSL allows multiple variables in one declaration: `float T = TIME * rate, moy = 0.0;`. The original `split_global_initializers()` did a simple `find('=')` on the whole line, treating everything after `=` as one initializer. This produced `float T;` (missing `moy`) and `T = TIME * rate, moy = 0.0;` (comma operator — wrong semantics).

Fix: split by top-level commas first (respecting `()`, `[]`, `{}` depth), extract the type from the first declarator, then process each declarator independently. Two helpers: `split_by_top_level_commas()` and `extract_glsl_type_from_first_declarator()`.

## Notes for later

- **naga 28 upgrade**: Attempted but blocked by a `windows` crate version conflict (`wgpu-hal` 28.0.1 wants `windows` 0.62, `gpu-allocator` 0.28.0 has 0.61). May fix the global initializer bug. Retry when the ecosystem settles
- **`split_global_initializers` is a workaround**: Remove it if a future naga version fixes the global initializer bug
- **Bool edge case (resolved)**: The old text-replacement approach had issues with word-boundary collisions (e.g. `srcPixel.r` when a bool was named `r`). Now resolved by using global variable declarations instead of text replacement
