# Testing - Workflow, Rules and Gotchas

On-demand deep-dive for the `tests` app (`src/apps/tests/`): the TDD workflow we develop features through, how to shape a test, and what the reference images do and don't allow. Read before adding or editing a test. Part of the guidelines set; `GENERAL.md` holds the always-on rules that apply outside this app too - *when* to add a snapshot test, when to run the suite, and the what-is-worth-unit-testing bar.

## Why start in `tests`

- It's faster. There's no UI to wire up or click through: you build a tiny graph (or drop in an input file), render a frame, and check the PNG.
- And the moment it passes you've got regression coverage you never have to think about again.

So the rule is: make the feature work and look right in `tests` first, then wire it into the editor.

## How to set up the test

Most of the time you'll write a graph test - a Rust `fn test() -> Result<Box<dyn ErasedDataNode>>` in `src/graph_tests/` that builds a `DataGraph` and returns it as the test's root node. The runner puts it through `ir::compile` as one compilation unit and renders the result (per-case variation comes from the variable overrides applied to the blackboard, not from rebuilding the graph; a `DtnVariable` node carries the declaration of the variable it reads, so the runner can seed the blackboard from the compiled desc). That's the go-to for exercising a node or a few nodes together (`LoadImage`, `ResizeImage`, video / audio / NDI, ...).

Some features aren't one graph, though - they're a whole pile of input files you want to throw at the same code: ISF shaders, 3D models, etc. For those, add a dedicated test *kind*. The file-based kinds today are ISF (`.fs` shaders in `src/isf_tests/`) and Shadertoy (`.frag` in `src/shadertoy_tests/`), both compiled through the shader pipeline.

Adding a new kind (Lua, 3D models, ...) is a few small, local steps:

1. Create `src/<kind>_tests/mod.rs` exposing `pub fn tests() -> Vec<TestDef>`. It builds the specs however the kind likes - walk a folder of input files (like `isf_tests`), hand-register Rust builders (like `graph_tests`), or anything else.
2. Add `mod <kind>_tests;` in `main.rs`.
3. Add a `Kind` variant in `test_kind.rs`

Everything else - filtering, the `failing/` convention, sidecar JSON5 cases, reference handling - is shared by the runner and comes for free. `80-Runtime Graph Snapshot Tests.md` covers the design.

## Authoring a graph test

- **A graph test's `test()` reads as prose** - build the feature, set the output, in ~15 lines. Vertex data, attachment plumbing and shader constants live in file-local helpers *below* it (`fn cube_mesh() -> (Vec<f32>, Vec<u32>)`, `fn triangle(color, offset)`); `renderer_3d/gbuffer/mod.rs` is the reference shape. **Test helpers are never shared between test files** - a test must be readable in one file, and that is worth three copies of a cube mesh. A test also contains only what its picture needs: no blend state, index buffer or clear color the feature under test doesn't exercise (a blend state on an opaque triangle is invisible, so it reads as meaningful when it isn't). Each file opens with a `//!` doc saying what the test proves and why the picture looks the way it does.
- **Make the picture prove the feature, not merely display it.** Draw the geometry that *would* look wrong if the feature were broken: `depth_buffer` draws the far triangle **second**, so painter's order alone cannot produce the correct image. A test that would still pass with the feature disabled is not testing it.
- **A comparison test varies exactly one thing.** `depth_buffer`'s three panels share every setting but the `DepthStencilState` field under test, so the picture isolates the variable. Two panels differing in two ways prove neither.

## json parametrization

Whatever the kind, a test can sit next to a `.json5` sidecar listing cases - each one tweaking resolution, frames, or variables (a shader INPUT, a camera position, whatever) and getting its own reference image.

## The loop

1. Create the smallest test that exercises the feature (the README's "Adding a Graph Test" walks through it).
2. Iterate and look at the output. To see it bigger without editing any committed file:
   - `cargo run -p tests -- --file <name> --preview 1920x1080` renders at an exact size - the usual one.
   - `cargo run -p tests -- --file <name> --preview *2.5` to scale up while preserving the aspect ratio, for the few tests where aspect ration matters
   - Either way the render lands in `tmp/` and nothing gets compared or written to refs. Drop the flag and you're back to normal - nothing to undo.
3. Once it looks right, run with `--create-refs` to lock in the reference image at the default (low) resolution.
4. Commit the test and its reference PNG.
5. Now wire the feature into the editor.

## Reference images

- **Interpret failures as judgment calls** - when a test breaks, decide whether the change is intended or a regression. Weigh both options seriously. Ask the user whenever there is the slightest doubt before updating reference images.
- **ISF snapshot tests are reference-matched, not arbitrary** - Coollab must visually match the reference ISF implementation. Visible image diffs are regressions, never reference updates. Only sub-perceptual changes (a handful of pixels with near-zero channel difference) are acceptable, and even those must be surfaced to the user before refreshing the ref
  - **The web ISF implementation (editor.isf.video / interactive-shader-format-js) has known rendering bugs** - don't treat it as authoritative where they apply; desktop VVISF (VDMX / mac ISF Editor app) is the reference of last resort. Known bugs: (1) regex macro expansion truncates `IMG_PIXEL(img, vec2(a, b))` at the inner comma into the broadcast `vec2(a)` - hoist the coord into a variable to compare (`vec2 c = ...; IMG_PIXEL(img, c)`); (2) `IMG_PIXEL` divides the coord by RENDERSIZE instead of the image's own size, wrong for inputs whose size differs from the render (its own `IMG_NORM_PIXEL` path contradicts it); (3) `"FLOAT": true` buffers are silently disabled ("float buffers have a lot of problems in webgl"), so feedback accumulation is quantized to 8 bits there.

## Don't forget unit tests

The snapshot proves the whole thing renders right, but it won't tell you which helper broke when it doesn't. So alongside the snapshot, you should still add some unit tests for the fiddly bits - a parser, a math routine, an edge case. `guidelines/GENERAL.md`'s "Add many unit tests, but only for non-trivial logic" is the guide for what's actually worth covering.

## Gotchas

- **A test `Kind`'s `#[strum(serialize = "...")]` string and a test's folder are baked into every reference-image filename** - refs are named `<test>-<case>-<kind>-<folder>.png`. So renaming either means `git mv`-ing the matching refs in the same commit; the runner reports the un-renamed ones as stale rather than failing silently. Rename freely - just do the `git mv` sweep. The serialize string is also the `--kind` CLI filter value, so update the docs that quote it.
- **A folder test and a flat test produce the same reference filename** - `file` and `folder` come from the module path, so `renderer_3d/foo/mod.rs` and `renderer_3d/foo.rs` both give `foo-…-graph-renderer_3d.png`. Collapsing a folder test to a flat file (once its `.wgsl` files are trivial enough to inline as consts) therefore needs no ref rename at all.

## See also

- [src/apps/tests/README.md](../src/apps/tests/README.md) - the mechanics: adding tests, running the suite, the `--preview` flag, reference naming, the `failing/` folder.
- `post-mortems/29-Snapshot Test Infrastructure.md` and `post-mortems/80-Runtime Graph Snapshot Tests.md` - the design of the runner and the IrGraph extension.
