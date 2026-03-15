# Function Reordering for Forward Declarations

## Problem

naga's GLSL frontend requires functions to be defined before they are called. Many ISF shaders from the web use forward declarations (declaring a function signature before its body appears later). This causes compilation to fail with "Unknown function" errors.

Example: `blobby_tunnel.fs` forward-declares `Object scene(vec3);`, calls `scene()` in `getNormal()`, then defines `scene()` later.

## Decision

Add a text-level preprocessing step (`reorder_functions()` in `reorder_functions.rs`) that:
1. Parses code into segments (global code vs function definitions vs forward declarations)
2. Removes forward declarations
3. Builds a call graph by detecting function calls (`identifier(` pattern, not just identifier presence)
4. Topologically sorts functions using `petgraph::algo::toposort` so callees come before callers
5. Reassembles: all global code first, then sorted functions

## Alternatives considered

### Patch naga to support forward declarations

Would fix the root cause, but naga is an external dependency we don't control. Too much effort and maintenance burden.

## Key decisions

**Text-level, not AST-level**: Consistent with all other preprocessing steps in `compile_isf.rs` (`split_global_initializers`, `expand_isf_image_calls`, etc.). Comments are already stripped at this point, so byte-level parsing is safe.

**Reuse petgraph for topological sort**: The runtime already uses `petgraph::algo::toposort` for node execution ordering. No reason to reimplement.

**Place after `opengl_to_vulkan_compat`, before `split_global_initializers`**: The code is in near-final form but global initializers haven't been moved yet, keeping parsing straightforward.

**All globals emitted before all functions**: Safe because GLSL globals (structs, variables, `#define`s) are visible to everything that follows. Simpler than trying to preserve interleaving.

**Circular dependencies produce an error**: Mutual recursion is legal GLSL (via forward declarations), but naga fundamentally cannot compile it regardless of ordering. We report a clear error rather than silently failing.

## Known limitations

- **Functions inside `#ifdef` blocks**: The `#ifdef`/`#endif` lines surrounding a function become separate global segments, splitting the conditional. Rare in practice.
