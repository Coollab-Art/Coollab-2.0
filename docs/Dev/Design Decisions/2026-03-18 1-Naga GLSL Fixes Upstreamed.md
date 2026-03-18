# Naga GLSL Fixes Upstreamed

## Context

Coollab's compiler had ~500 lines of text-level preprocessing to work around naga bugs where naga rejects valid GLSL. We fixed three directly in our naga fork. Fixes 1 and 2 removed the corresponding Coollab workarounds. This supersedes `Dead Code Stripping for naga.md` and `Default Returns for naga.md`.

## Fix 1: Dead code after return/discard

### Problem

naga's GLSL parser continues parsing statements after `return`/`discard`, creating expressions in the Arena, then culls the statements via `ctx.body.cull()`. The expressions remain orphaned, and the validator rejects them as `UnvisitedExpression`.

### Alternatives

1. **Post-process naga IR** to remove orphaned expressions — tightly coupled to naga internals.
2. **Skip parsing after terminator** (chosen) — in `parse_compound_statement()`, after a terminator is recorded, consume tokens to the matching `}` without lowering to IR. Prevents orphaned expressions entirely. ~15 lines added to naga.

### Scope decision

Dead code after complete if/else chains (where all branches return) does NOT cause naga validation errors — statements aren't culled in that case, so expressions stay visited. The user confirmed this was out of scope for the naga fix.

## Fix 2: Non-void functions without return on all paths

### Problem

naga's `ensure_block_returns()` inserts bare `Return { value: None }` at the end of blocks that don't terminate. For non-void functions, the validator rejects this type mismatch. The GLSL spec (6.1) says missing returns in non-void functions are undefined behavior, not an error.

### Alternatives

1. **Modify `ensure_block_returns()` to accept a return type** — this function is used by both the GLSL and WGSL frontends. For WGSL, bare `return;` in non-void functions is already a language error, so inserting zero values there would hide bugs. Changing the signature ripples through all callers.
2. **Patch bare returns after `ensure_block_returns()`** (chosen) — in `add_function()`, create a `ZeroValue` expression and recursively replace `Return { value: None }` with `Return { value: Some(zero) }`. Only applies to the GLSL frontend where the spec permits it. ~20 lines added to naga.

We chose patching because `ensure_block_returns()` is shared with the WGSL frontend where we don't want this behavior, and it lacks access to the expression arena.

## Fix 3: `sampler2D` as function parameter

### Problem

naga doesn't support `sampler2D` (or any combined image+sampler type) as a function parameter ([wgpu#5256](https://github.com/gfx-rs/wgpu/issues/5256)). This is valid Vulkan GLSL. Shadertoy-style shaders commonly pass `sampler2D` through helper functions (e.g. `vec3 tex3D(sampler2D tex, vec3 p, vec3 n)`).

### Approach: split at parse time

naga's IR uses separate `Image` and `Sampler` types — there is no combined sampler type in the IR. Rather than adding one (which would ripple through every backend), we split `sampler2D` parameters into two IR parameters during GLSL parsing:

`sampler2D tex` → `texture_2d<f32> tex` + `sampler tex_sampler`

### How it works

1. **Parsing** (`parser/functions.rs`): `peek_combined_sampler_type()` detects combined sampler type names. When found, `parse_combined_sampler_type()` (in `types.rs`) converts them to separate Image and Sampler types.

2. **Context** (`context.rs`): `add_combined_sampler_arg()` adds two IR parameters and registers the sampler pairing in `ctx.samplers`, so `texture(tex, ...)` calls in the function body automatically find the correct sampler.

3. **Overload metadata** (`ast.rs`): `combined_sampler_pairs: Vec<(usize, usize)>` on `Overload` records which parameter pairs came from a combined sampler.

4. **Call-site expansion** (`functions.rs`): When calling a function with combined sampler parameters, arguments that have a sampler pairing in `ctx.samplers` are automatically expanded from one argument to two (image + sampler).

### Alternatives

1. **Add a combined sampler type to naga's IR** — would require changes to every backend (WGSL, SPIR-V, MSL, HLSL, GLSL-out). Massive scope.
2. **Monomorphize functions in Coollab** — generate per-image specializations at the text level. Complex, fragile, and doesn't help other naga users.
3. **Split at parse time** (chosen) — ~250 lines in the GLSL frontend only, transparent to the rest of naga. All 200+ naga tests pass.

### Type coverage

`parse_combined_sampler_type()` handles all GLSL combined sampler types: `sampler{1D,2D,3D,Cube}`, arrayed variants, multisampled variants, integer variants (`isampler*`, `usampler*`), and shadow variants (`*Shadow`).

### Test

`combined-sampler-param.frag` tests basic `sampler2D`, shadow `sampler2DShadow`, and pass-through (combined param forwarded to another function).

## Future work

- Forward declarations: fixed in naga via two-phase parse, `reorder_functions.rs` removed (see `Forward Declarations in naga.md`)
- ~~Global initializers~~ Fixed in naga, `split_global_initializers()` removed (see `Non-const Global Initializers in naga.md`)
- The remaining Coollab workaround (bare uniforms) could also be fixed in naga
