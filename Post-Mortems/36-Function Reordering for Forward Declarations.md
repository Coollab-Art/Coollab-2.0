# Function Reordering for Forward Declarations

*2026 March 15*

> **Superseded**: This workaround was removed after we fixed forward declarations directly in naga. See `44-Forward Declarations in naga.md`.

## Problem

naga's GLSL frontend requires functions to be defined before they are called. Many ISF shaders from the web use forward declarations (declaring a function signature before its body appears later). This causes compilation to fail with "Unknown function" errors.

Example: `blobby_tunnel.fs` forward-declares `Object scene(vec3);`, calls `scene()` in `getNormal()`, then defines `scene()` later.

## Decision

Add a text-level preprocessing step (`reorder_functions()` in `reorder_functions.rs`) that:
1. Parses code into segments (global code vs function definitions vs forward declarations)
2. Removes forward declarations
3. Builds a call graph by detecting function calls (`identifier(` pattern, not just identifier presence)
4. Groups overloaded functions (same name) as a single node in the dependency graph
5. Topologically sorts function groups using `petgraph::algo::toposort` so callees come before callers
6. Reassembles: all global code first, then sorted function groups (original order preserved within each group)

## Alternatives considered

### Patch naga to support forward declarations

Would fix the root cause, but naga is an external dependency we don't control. Too much effort and maintenance burden.

### Distinguish overloads by parameter signature

Parse parameter types from definitions to treat each overload as a separate node. Rejected because at call sites we can't resolve which overload is being called without full GLSL type inference. Grouping is simpler and handles all cases.

## Key decisions

**Text-level, not AST-level**: Consistent with all other preprocessing steps in `compile_isf.rs` (`split_global_initializers`, `expand_isf_image_calls`, etc.). Comments are already stripped at this point, so byte-level parsing is safe.

**Reuse petgraph for topological sort**: The runtime already uses `petgraph::algo::toposort` for node execution ordering. No reason to reimplement.

**Place after `opengl_to_vulkan_compat`, before `split_global_initializers`**: The code is in near-final form but global initializers haven't been moved yet, keeping parsing straightforward.

**All globals emitted before all functions**: Safe because GLSL globals (structs, variables, `#define`s) are visible to everything that follows. Simpler than trying to preserve interleaving.

**Circular dependencies produce an error**: Mutual recursion is legal GLSL (via forward declarations), but naga fundamentally cannot compile it regardless of ordering. We report a clear error rather than silently failing.

**Call detection requires `(`**: `contains_function_call()` checks for `identifier(` (with optional whitespace) rather than just `identifier`. A bare `contains_keyword()` would create false dependency edges from variables that happen to share a name with a function.

**Overloads grouped as single dependency node**: Functions with the same name (e.g. `dither8x8(vec2, float)` and `dither8x8(vec2, vec3)`) are grouped together. Dependency edges are only between groups. Original order is preserved within each group. This avoids false cycles when one overload calls another (e.g. `line_group.fs` has three `dither8x8` overloads calling each other).

## Known limitations

- **Functions inside `#ifdef` blocks**: The `#ifdef`/`#endif` lines surrounding a function become separate global segments, splitting the conditional. Rare in practice.
