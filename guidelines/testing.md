# Testing - Workflow, Rules and Gotchas

On-demand deep-dive for the `tests` app (`src/tests/`): the TDD workflow we develop features through, how to shape a test, and what the reference images do and don't allow. Read before adding or editing a test. Part of the guidelines set; `GENERAL.md` holds the always-on rules that apply outside this app too - *when* to add a snapshot test, when to run the suite, and the what-is-worth-unit-testing bar.

## Why start in `tests`

- It's faster. There's no UI to wire up or click through: you build a tiny graph (or drop in an input file), render a frame, and check the PNG.
- And the moment it passes you've got regression coverage you never have to think about again.

So the rule is: make the feature work and look right in `tests` first, then wire it into the editor.

## How to set up the test

Most of the time you'll write a graph test - a Rust `fn test() -> Result<Box<dyn ErasedHirNode>>` in `src/graph_tests/` that builds a `HirGraph` and returns it as the test's root HirNode (the README's [Adding a Graph Test](../src/tests/README.md#adding-a-graph-test)). That's the go-to for exercising a HirNode or a few HirNodes together (`LoadImage`, `ResizeImage`, video / audio / NDI, ...).

Some features aren't one graph, though - they're a whole pile of input files you want to throw at the same code: ISF shaders, 3D models, etc. For those, add a dedicated test *kind*. The file-based kinds today are ISF (`.fs` in `src/isf_tests/`) and models (`model.gltf` & co in `src/model_tests/`).

**A feature of Coollab's own formats - the node graph, a built-in scene, the table format - gets a Coollab-format test** (`src/coollab_tests/`, the README's [Adding a Coollab-format Test](../src/tests/README.md#adding-a-coollab-format-test)): a project's graph scene, the scenes it runs and what the editor writes into its simulation, built as the editor's preview builds it. A graph test of the same feature would skip the lowering of the `UiGraph`, which is where the format lives. Its scenes come from files beside the test read through their format (an ISF, a CSV), as a project's copies do, not from HirNodes built in the test.

Adding a new kind (Lua, Python, ...) is a few small, local steps:

1. Create `src/<kind>_tests/mod.rs` exposing `pub fn tests() -> Result<Vec<TestDef>>`. For a file-based kind, hand `test_discovery::discover_tests` a `KindLayout` and map the results - it does the walk and enforces the layout. `graph_tests` instead hand-registers Rust builders.
2. Add `mod <kind>_tests;` in `lib.rs`.
3. Add a `Kind` variant in `test_kind.rs`

Everything else - filtering, the `failing/` convention, config JSON5 variants, reference handling - is shared by the runner and comes for free. `80-Runtime Graph Snapshot Tests.md` covers the design.

## Where a test's files go

**One file, or a folder named after the test**, exactly `src/<kind>_tests/<group>/<test>`, with **fixed** names inside the folder (`shader.fs`, `model.gltf`, `mod.rs`, `config.json5`), so renaming a test is renaming one directory. Several entry files in one folder are several *sources* of that test, not several tests (see below). The layout is in [the README](../src/tests/README.md#directory-structure).

## Sources: things that must render identically

A test's *variants* must differ (each gets its own reference); its *sources* must agree (they share one). Reach for sources whenever a doc comment is about to claim two things produce the same picture - the same model exported to several formats, one image reached through `HirLoadFile` and through `HirEmbeddedFile`. The mechanics are in [the README](../src/tests/README.md#sources-several-inputs-one-reference).

- **No looser tolerance for a source that nearly matches.** Sharing the reference *is* the assertion, so there is deliberately no per-source `ssim`.
- **A source that can't agree isn't dropped, it moves down a rung.** Give it a sibling test whose subject is narrowed to what it can express, so the format keeps its coverage. `model/core/unit_cube` (geometry: glTF, PLY, STL) and `unit_cube_material` (colored: OBJ and glTF, the two that carry a material) are that ladder.
- **Don't author around an importer bug to make a source agree - keep the input, in `failing/`.** Fixing the input, or deleting it, buries the bug; a `failing/` test whose reference holds the wrong-but-current render records that we know (`model/failing/unit_cube_obj`).
- **Every input a variant names must exist in every source** - a source ignoring one would render two variants identically against two different references. A value a single source reads privately is fine, as long as it is no input of its root and no config names it.

## Groups

A group is the single folder level between the kind and the test (`atomic`, `renderer_3d`, `text`, `core`, ...). Two names carry meaning - `failing` and `_extras*`; see the README's [groups](../src/tests/README.md#groups-with-a-meaning-failing-and-_extras), and `GENERAL.md` for keeping `_extras*` out of a local run.

## Authoring a graph test

- **A graph test's `test()` reads as prose** - build the feature, set the output, in ~15 lines. Vertex data, attachment plumbing and shader constants live in helpers *below* it (`fn cube_mesh() -> (Vec<f32>, Vec<u32>)`, `fn triangle(color, offset)`); `renderer_3d/gbuffer/mod.rs` is the reference shape.
  - **A helper hides plumbing, never the subject**: what the test is about is built in `test()` itself, so the test reads as an example of it. A helper building the feature under test leaves the test showing nothing.
  - **A helper several tests use lives at their nearest common ancestor** - the group's `mod.rs`, the tests crate's root for several groups - rather than copied into each file: copies drift, and a fix to one leaves the others testing a different scene. It takes parameters for what really differs between its callers, never one flag per test: a helper growing a flag for each new caller is two helpers. Changing it moves every reference it feeds, each judged as usual.
  - **Promote into `compiler` only what the compiler should own on its own merits** (`HirConstantSampler`, `flat_color_initial`), never as a way to share test code.
  - A test also contains only what its picture needs: no blend state, index buffer or clear color the feature under test doesn't exercise (a blend state on an opaque triangle is invisible, so it reads as meaningful when it isn't). Each file opens with a `//!` doc saying what the test proves and why the picture looks the way it does.
- **Write both an atomic test and a real-life one - and keep the atomic one atomic.** An atomic test brings in a HirNode other than the one under test *only* when the test cannot function without it: `text/text_template` feeds itself `HirConstant<TextValue>`s rather than routing floats through `HirFloatToText`, and `text/float_to_text_shortest` is a graph of exactly one HirNode. But the mixed test is wanted *as well*, not instead - `text/formatted_message` is the arrangement the HirNodes exist for, and only it can show they compose. `math/math_expression` is the legitimate exception to the first bit: a Float output cannot be snapshotted at all without a formatting HirNode.
  - **The two tiers do not need to be separate folders, and preferably aren't.** A group named for a subject area (`text/`, `math/`) holds both side by side - the group is the subject, not the tier. `atomic/` and `renderer_3d/` predate that and split by tier instead; prefer the subject-area shape for a new group.
- **A HirNode's constructor config gets one test per configuration - all of them, and never one test that joins several.** A variant only gives the root's *inputs*, so it cannot reach config baked at construction: each setting is its own test, because each is its own behaviour to assert. `atomic/resize_image` / `resize_image_fixed` and `text/float_to_text_shortest` / `float_to_text_decimals` are those pairs - note neither format gets to be the bare `float_to_text`, since neither is privileged. Don't instead instantiate the HirNode once per setting and add a HirNode to join the results into one output - that couples an atomic test to a HirNode it isn't about (see above).
- **Make the picture prove the feature, not merely display it.** Draw the geometry that *would* look wrong if the feature were broken: `depth_buffer` draws the far triangle **second**, so painter's order alone cannot produce the correct image. A test that would still pass with the feature disabled is not testing it.
- **A comparison test varies exactly one thing.** `depth_buffer`'s three panels share every setting but the `DepthStencilState` field under test, so the picture isolates the variable. Two panels differing in two ways prove neither.

## Text snapshots, for the HirNodes that draw nothing

A test whose graph outputs a String is snapshotted as `.txt` and compared exactly ([the README](../src/tests/README.md#what-a-test-produces)). That is how a HirNode with no picture gets end-to-end coverage - `HirMathExpression`, and later the damping and interpolation HirNodes.

- **The graph formats its own text.** The runner never turns a value into a string on a test's behalf. Feed a float through `HirFloatToText`, which owns the spelling (`FloatTextFormat::Shortest` or `Decimals(n)`), and assemble several with `HirTextTemplate`. When a test needs a value type no conversion HirNode covers yet, write that HirNode - it is one a user will want anyway.
- **A Table is one exception: the runner writes it as a CSV** (`.csv`), as it encodes an image as a PNG - a Table is what the table operations give, and no HirNode formats one into a string. Its cells are spelled as a table authored in an app holds them, one spelling for every test, so a reference reads as the table the user sees.
- **An Event is the other: the runner writes whether it fired that frame** (`triggered` or `untriggered`, a `.txt`): no HirNode a user wires turns an event into text. A test of what fires checks the frames around the one it should fire on.

## json parametrization

Any test folder can hold a `config.json5` listing variants, each getting its own reference image - every field is documented in [the README](../src/tests/README.md#custom-test-configuration-configjson5). Two rules about using it:

**Declare `counters` only for the contract of an optimization, never for what a graph happens to expand into.** "Frame 5 of a static graph executes nothing" and "this copy happens once, and only once" are what an optimization promises, and hold on any GPU, lavapipe included; "4 passes" is an expansion detail, like an IrNode count (`GENERAL.md`, "Don't pin what a HirNode expands into"). A feature whose point is a copy saved or an op skipped declares the count that proves it, in the same change. A frame's counts leave out what instantiation already ran - every op whose inputs are constants (`Graph Warm-Up.md`) - so a still image's work never shows in frame 0: count it on an animated graph, or assert it in a unit test.

**Don't declare a `render_size` without a reason.** The shared 128x96 default is the right size for almost everything, and a resolution copied from somewhere else (an upstream reference render, say) is not a size *we* chose. When a test genuinely needs one, say why in a comment - `core/metal_rough_spheres`, `atomic/resize_image` and `compute/write_gradient` are the ones that do.

## Importing a shader

- **An imported shader's `DESCRIPTION` reads `"<why it earns a place as a test> // <the upstream description>"`** (`rgb_display.fs`: `"Global variables computed from a uniform // Your shader description"`). It puts the reason the shader is in the suite where you find it, so don't strip the prefix, and add one when importing.
- **An imported shader's license goes in `CREDIT`** (`"pschroen (MIT). Converted from ..."`) **or in a plain comment below the header** - ISF has no `LICENSE` key. A license that requires retaining its notice (gl-transitions ships a BSD-3 shader) keeps its full text in that comment.

## The loop

1. Create the smallest test that exercises the feature.
2. Iterate and look at the output. `--preview 1920x1080` (or `--preview *2.5`) renders bigger into `tmp/` without comparing or writing refs ([flags](../src/tests/README.md#quick-start)).
3. Once it looks right, run with `--create-refs` to lock in the reference image at the default (low) resolution.
4. Commit the test and its reference PNG.
5. Now wire the feature into the editor.

## Reference images

A failing test is a judgment call, per `GENERAL.md`. On top of that:

- **A test that differs between CI's GPUs is a shader to make deterministic, not a reference to refresh** - see "Writing shaders that render the same on every GPU" in `guidelines/glsl.md`.
- **A chaotic simulation's late frame is a checked test, never a looser `ssim`.** Where the GPUs part on float precision alone, which no ordering fixes (a pile of colliding particles a few seconds along), the image test keeps the frames that still match everywhere, and a checked sibling asserts what the late frame promised (the README's [checked tests](../src/tests/README.md#checked-tests)).
- **ISF snapshot tests are reference-matched, not arbitrary** - Coollab must visually match the reference ISF implementation. Visible image diffs are regressions, never reference updates. Only sub-perceptual changes (a handful of pixels with near-zero channel difference) are acceptable, and even those are named to the user when the ref is refreshed
- **Model refs are ours, and are mostly only a regression baseline.** `refs/` holds what our 3D renderer currently produces, flaws included, so a model test going red means "something moved", not "we got it wrong". The renders we are *aiming* at are the upstream Khronos ones in `refs-gltf/`, compared on demand with `--refs-override`. A green line there is a chore: the test graduates, in the two steps the README's [foreign reference set](../src/tests/README.md#comparing-against-a-foreign-reference-set) section gives - skipping the second leaves a "validated" baseline that was never validated.

## Don't forget unit tests

The snapshot proves the whole thing renders right, but it won't tell you which helper broke when it doesn't. So alongside the snapshot, you should still add some unit tests for the fiddly bits - a parser, a math routine, an edge case. `guidelines/GENERAL.md`'s "Add many unit tests, but only for non-trivial logic" is the guide for what's actually worth covering.

The editor's own tests - a headless `TestEditor` driven with commands, clicks and keys, asserting logical state rather than images - follow different rules: see "Testing the editor" in `guidelines/editor.md`.

## Gotchas

- **Renaming a test's kind or group, or moving a test between groups, moves its refs** - `git mv` the matching `refs/` folder in the same commit (the README's [reference naming](../src/tests/README.md#reference-file-naming)). The kind's serialize string is also the `--kind` CLI value, so update the docs that quote it.
  - **A multi-frame or multi-variant test has no bare `<name>.png` to move**, and `git mv` fails the *whole* invocation on one bad source, silently leaving the good ones behind. Move a group's refs with one `git mv refs/<kind>/<old>/ refs/<kind>/<new>/` on the folder, or glob `<name>-*` alongside `<name>.png`.
- **The web ISF implementation (editor.isf.video / interactive-shader-format-js) has known rendering bugs** - don't treat it as authoritative where they apply; desktop VVISF (VDMX / mac ISF Editor app) is the reference of last resort. Known bugs: (1) regex macro expansion truncates `IMG_PIXEL(img, vec2(a, b))` at the inner comma into the broadcast `vec2(a)` - hoist the coord into a variable to compare (`vec2 c = ...; IMG_PIXEL(img, c)`); (2) `IMG_PIXEL` divides the coord by RENDERSIZE instead of the image's own size, wrong for inputs whose size differs from the render (its own `IMG_NORM_PIXEL` path contradicts it); (3) `"FLOAT": true` buffers are silently disabled ("float buffers have a lot of problems in webgl"), so feedback accumulation is quantized to 8 bits there.

## See also

- [src/tests/README.md](../src/tests/README.md) - **the single home for the mechanics**: the directory layout, every CLI flag, each `config.json5` field, reference naming, the group conventions, benchmark output. This file covers only the judgment calls on top of them, and links there rather than restating.
- `post-mortems/29-Snapshot Test Infrastructure.md` and `post-mortems/80-Runtime Graph Snapshot Tests.md` - the design of the runner and the IrGraph extension.
- `src/tests/` also holds two tools: `test-pattern-generator/`, which generates the images the snapshot tests read, and `isf-reference-compare/`, which renders our ISF tests through the reference ISF implementation - an investigation tool to reach for **rarely**, when reading the VVISF-GL source hasn't settled what official ISF does. Read its README first.
