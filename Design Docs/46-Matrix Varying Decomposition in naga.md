# Matrix Varying Decomposition in naga

*2026 March 18*

## Context

ISF vertex shaders can pass matrix varyings (e.g. `out mat2 rotmat;`) to fragment shaders. Coollab had ~120 lines of code to decompose matrices into column vectors at the text level (`matrix_column_info`, `matrix_column_varying_name`, `matrix_global_declarations`, `matrix_reconstructions`, `matrix_decompositions`, plus the matrix arm in `assign_varying_locations`). We fixed this in naga instead.

## Audit of remaining naga workarounds

Before implementing, we audited all remaining naga workarounds in `compile_isf.rs` to identify which ones could be fixed in naga vs which are inherent to the OpenGL-to-Vulkan translation.

### Valid Vulkan GLSL (naga should support)

- **Array varyings** with explicit locations — already supported by naga (discovered during audit)
- **Matrix varyings** with explicit locations — not supported, fixed in this PR

### OpenGL-only (naga is correct to reject, Coollab workaround is appropriate)

- **Bare uniforms** without `layout(binding=X)` — `strip_bare_uniforms()` stays
- **Auto-assign varying locations** — `assign_varying_locations()` stays (simplified)
- **`texture2D`, `gl_VertexID`, `gl_InstanceID`** — `opengl_to_vulkan_compat()` stays
- **`gl_FragColor`** — explicit `out vec4` declaration stays

## naga fix: `arg_type_walker` matrix arm

### How it works

naga's GLSL frontend uses `arg_type_walker()` in `functions.rs` to recursively decompose composite types for entry point IO. It already handled arrays and structs. We added a `TypeInner::Matrix` arm that:

1. Extracts the starting location from the binding
2. Creates a column vector type (`vec2` for `mat2`, etc.)
3. Iterates over columns, creating `AccessIndex` expressions and assigning consecutive locations

This follows the GLSL 4.60 spec, Section 4.4.1: matrix varyings consume one location per column.

### Overlap detection

naga's validator already catches overlapping locations for both arrays and matrices. We verified this empirically. This means Coollab's `assign_varying_locations()` is safe — if it ever had a bug producing overlapping locations, naga would reject the shader.

## Coollab simplification

With the naga fix, all matrix-decomposition machinery in `compile_isf.rs` was deleted (~120 lines: matrix column info, reconstructions, decompositions, fragment-shader wrapper main). `assign_varying_locations()` now just prepends `layout(location=N)` and uses `matrix_location_count()` to advance the counter correctly. `parse_varying()` handles scalars, arrays, and matrices uniformly.
