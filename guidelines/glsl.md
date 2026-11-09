# GLSL / Shader Compilation

On-demand deep-dive for shader compilation (the `glsl-utils` crate for AST work and naga lowering, `compiler`'s `shader_interface` for reflection, the `isf` crate in `scene-formats/` for the ISF pipeline). Read before touching GLSL transforms, UBO/bind-group reflection, or the Y-flip convention. Part of the guidelines set; `GENERAL.md` holds the always-on rules.

## Writing shaders that render the same on every GPU

For the shaders of the nodes we ship (`src/apps/editor/res/Library`) and of the tests. A project must look the same on every machine and in the browser Player, and one set of snapshot references is shared by CI's lavapipe, WARP and Metal (`77-CI Tests and Release Builds.md`).

- **No `fract(sin(x) * 43758.5453)` hash.** `sin`'s precision is vendor-specific, so every random value comes out different on each GPU. Use the integer hash instead: copy the `DETERMINISTIC HASH FUNCTIONS` block from `src/tests/src/isf_tests/generator/cloudy_shapes.fs`, feed floats in through `floatBitsToUint`, and map the result to [0, 1) with `float_0_to_1_from_uint`.
  - Hash *exact* values only: a cell id from `floor`, a pixel coordinate, `TIME`. The bits of a computed float differ between GPUs as much as the float itself does.
- **Guard what can be NaN** - `normalize` of a vector that can be zero, `sqrt`/`pow` of a negative, a division by zero. GPUs disagree on these: one returns 0, another returns NaN, which then spreads to black. Write `v / max(length(v), 1e-20)`, not `normalize(v)`, when `v` can vanish.
- **No exact equality on a computed float** (`length(d) == 0.`): it holds on one GPU and not on another.
- **Don't index a vector by a variable** - `mask[channel]` inside a loop compiles here but dynamic vector indexing is restricted or slow across GLSL versions and drivers. Unroll it: name the channels and write the expression out. Constant loop bounds are fine - it is the *index* that has to be.
- **Declare the vertex-attribute width you actually feed** (`vec3f`) and widen at the use site (`vec4f(position, 1.0)`). wgpu silently fills missing components from `(0, 0, 0, 1)`, but `VertexAttributes` reads each attribute's component count off the shader, so a wider declaration than the buffer misreads it. See `143-Geometry Pass Everywhere.md`
- **What remains is precision drift** (blurs, feedback loops, long raymarches). Cover it with a per-test `ssim` in the test's sidecar, with the measured value in a comment, and only for differences you can't see. A visible difference means the shader isn't deterministic yet.
  - Full bit-exactness across platforms is unreachable regardless: GLSL and WGSL specify only accuracy *bounds* for `sin`/`cos`/`pow`/`exp`/`log`, and drivers contract multiply-adds differently. When a feedback shader drifts across platforms, suspect shader-level threshold fragility (comparing against exact integers) before sampler precision.
- Changing a test shader this way changes what it renders, so its references get regenerated - say so when you do it, since ISF references are otherwise never refreshed for a visible change (`guidelines/testing.md`).

## Rules

- **All GLSL transforms go through the AST**: `glsl_utils::ast::parse` -> `&mut TranslationUnit` visitors -> `ast::emit`. Never manipulate GLSL source byte-by-byte (`bytes[i] as char`, manual paren-matching): it corrupts non-ASCII. See `26-Early Comment Stripping.md` and `79-GLSL AST.md`
- **Run naga's own suite after touching the fork** - `cargo test -p naga` from `src-external/wgpu`, not just our snapshot tests. The fork's `forward-declarations` patch parses in two phases that both lex the whole source, so a new patch touching lex-time handling runs twice: guard it on `ParsePhase::CollectSignatures`.
  - One upstream test, `wgsl_errors::recursion_depth_template`, overflows the stack at the default size on Windows debug builds - it exhausts the thread stack before naga's parser recursion limit. Run with `RUST_MIN_STACK=33554432` to get a clean pass; it is unrelated to our GLSL patches.
- **Hand wgpu a WGSL/GLSL string, never a naga module** - the workspace `naga` is a fork (`src-external/wgpu/naga`) and `wgpu` bundles its own, so `wgpu::ShaderSource::Naga(module)` won't typecheck with ours. Keep the fork rebased onto the *same* release as the wgpu we depend on, or the naga that writes our WGSL drifts from the naga that validates it. Any enum the two share (`StorageFormat` / `TextureFormat`) needs a written-out mapping (`map_storage_formats!`). See `101-MakeShader and MakeRenderPipeline Nodes.md`

## Gotchas

- **glsl-lang rejects non-ASCII in code, strips it in comments** - the lexer errors on a non-ASCII byte in code (a terse `invalid token`) but discards non-ASCII inside comments. `verify_ascii_outside_comments` turns that `invalid token` into a clear message. See `79-GLSL AST.md`
- **glsl-lang's visitors are pre-order only - there is no exit hook**, so enter/exit state (a scope stack, a depth counter) can't be kept through `Visitor`/`VisitorMut`. For identifier rewriting that respects scopes, use `glsl_utils::rewrite_unshadowed_variables` rather than writing a second hand walk. See `167-Sampler Alias Scope Resolution.md`
- **A GLSL type qualifier belongs to the declaration, not to each declarator** - `uniform vec4 a, b;` has one qualifier, on `InitDeclaratorList`'s `head`; the `tail` entries carry no type or qualifier. Reading a qualifier off `head` covers the whole declaration; what breaks on a multi-declarator list is anything needing a *per-name* value.
- **naga keeps declared-but-unused globals**, and bind-group reflection relies on it (ISF shaders declare inputs they never read). Never call `naga::compact` with `KeepUnused::No` in the compile pipeline; the `unused_globals_are_reflected` test is the tripwire. See `110-Bind Groups from Shader Reflection.md`
- **`half` is a reserved word in GLSL** - `vec2 half = 0.5 / IMG_SIZE(img);` fails to parse, and the error points at the *next* token, so it reads as a syntax error somewhere else. Reserved-but-unused words are a long list (`half`, `fixed`, `input`, `output`, `sampler3DRect`, ...); when a plausible-looking declaration will not parse, suspect the name before the syntax.
- **Y-coordinate convention** - Y-flip is split across vertex shader / `gl_FragCoord` / sampling functions / imported images / output blit. Adding another flip is almost always wrong - consult `post-mortems/18-ISF Y-Flip Fix for Ping-Pong Textures.md` first
