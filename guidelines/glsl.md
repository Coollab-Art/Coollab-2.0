# GLSL / Shader Compilation

On-demand deep-dive for shader compilation (the `glsl-utils` crate for AST work and naga lowering, `compiler`'s `shader_interface` for reflection, the `isf` crate in `scene-formats/` for the ISF pipeline). Read before touching GLSL transforms, UBO/bind-group reflection, or the Y-flip convention. Part of the guidelines set; `GENERAL.md` holds the always-on rules.

## Writing shaders that render the same on every GPU

For the shaders of the scenes we ship (`src/apps/editor/res/Library`) and of the tests. A project must look the same on every machine and in the browser Player, and one set of snapshot references is shared by CI's lavapipe, WARP and Metal (`77-CI Tests and Release Builds.md`).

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

- **naga's GLSL frontend needs `glsl_utils::NAGA_STACK_SIZE` (8 MB) of stack, and a missing one only shows in a released build.** `glsl_to_naga_module` runs on the calling thread: a task worker of a `Tasks` built with `worker_stack_size: Some(NAGA_STACK_SIZE)`, or wasm's main thread. `RUST_MIN_STACK` in `src/.cargo/config.toml` gives every thread that stack under `cargo run` and `cargo test` too, so a new `Tasks` that forgets the setting works in development and overflows on a large shader once packaged. See `230-Scene Compiles as Tasks.md`.

- **glsl-lang's visitors are pre-order only - there is no exit hook**, so enter/exit state (a scope stack, a depth counter) can't be kept through `Visitor`/`VisitorMut`. For identifier rewriting that respects scopes, use `glsl_utils::rewrite_unshadowed_variables` rather than writing a second hand walk, and to find which host-provided names a shader reads (its builtins), `glsl_utils::unshadowed_variables_read`, never a keyword scan of the source. See `167-Sampler Alias Scope Resolution.md`
- **A GLSL type qualifier belongs to the declaration, not to each declarator** - `uniform vec4 a, b;` has one qualifier, on `InitDeclaratorList`'s `head`; the `tail` entries carry no type or qualifier. Reading a qualifier off `head` covers the whole declaration; what breaks on a multi-declarator list is anything needing a *per-name* value.
- **`half` is a reserved word in GLSL** - `vec2 half = 0.5 / IMG_SIZE(img);` fails to parse, and the error points at the *next* token, so it reads as a syntax error somewhere else. Reserved-but-unused words are a long list (`half`, `fixed`, `input`, `output`, `sampler3DRect`, ...); when a plausible-looking declaration will not parse, suspect the name before the syntax.
- **Y-coordinate convention** - Y-flip is split across vertex shader / `gl_FragCoord` / sampling functions / imported images / output blit. Adding another flip is almost always wrong - consult `post-mortems/18-ISF Y-Flip Fix for Ping-Pong Textures.md` first
