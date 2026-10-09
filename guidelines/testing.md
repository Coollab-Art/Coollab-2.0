# Testing - Workflow, Rules and Gotchas

On-demand deep-dive for the `tests` app (`src/tests/`): the TDD workflow we develop features through, how to shape a test, and what the reference images do and don't allow. Read before adding or editing a test. Part of the guidelines set; `GENERAL.md` holds the always-on rules that apply outside this app too - *when* to add a snapshot test, when to run the suite, and the what-is-worth-unit-testing bar.

## Why start in `tests`

- It's faster. There's no UI to wire up or click through: you build a tiny graph (or drop in an input file), render a frame, and check the PNG.
- And the moment it passes you've got regression coverage you never have to think about again.

So the rule is: make the feature work and look right in `tests` first, then wire it into the editor.

## How to set up the test

Most of the time you'll write a graph test - a Rust `fn test() -> Result<Box<dyn ErasedDataNode>>` in `src/graph_tests/` that builds a `DataGraph` and returns it as the test's root node. The runner puts it through `ir::compile` as one compilation unit and renders the result (per-variant variation comes from the variable overrides applied to the blackboard, not from rebuilding the graph; a `DtnVariable` node carries the declaration of the variable it reads, so the runner can seed the blackboard from the compiled desc). That's the go-to for exercising a node or a few nodes together (`LoadImage`, `ResizeImage`, video / audio / NDI, ...).

Some features aren't one graph, though - they're a whole pile of input files you want to throw at the same code: ISF shaders, 3D models, etc. For those, add a dedicated test *kind*. The file-based kinds today are ISF (`.fs` in `src/isf_tests/`), Shadertoy (`.frag` in `src/shadertoy_tests/`) and models (`model.gltf` & co in `src/model_tests/`).

Adding a new kind (Lua, Python, ...) is a few small, local steps:

1. Create `src/<kind>_tests/mod.rs` exposing `pub fn tests() -> Result<Vec<TestDef>>`. For a file-based kind, hand `test_discovery::discover_tests` a `KindLayout` and map the results - it does the walk and enforces the layout. `graph_tests` instead hand-registers Rust builders.
2. Add `mod <kind>_tests;` in `main.rs`.
3. Add a `Kind` variant in `test_kind.rs`

Everything else - filtering, the `failing/` convention, config JSON5 variants, reference handling - is shared by the runner and comes for free. `80-Runtime Graph Snapshot Tests.md` covers the design.

## Where a test's files go

**One file, or a folder named after the test**, exactly `src/<kind>_tests/<group>/<test>` - three levels, no deeper - with **fixed** names inside the folder (`shader.fs`, `model.gltf`, `mod.rs`, `config.json5`), so renaming a test is renaming one directory. Several entry files in one folder are several *sources* of that test, not several tests (see below). The per-kind table and what counts as a companion asset are in [the app's README](../src/tests/README.md#directory-structure); `test_discovery` errors on a violation rather than silently skipping the test.

## Sources: things that must render identically

A test's *variants* must differ (each gets its own reference); its *sources* must agree (they share one). Reach for sources whenever a doc comment is about to claim two things produce the same picture - the same model exported to several formats, one image reached through `DtnLoadFile` and through `DtnEmbeddedFile`. Several entry files in a test folder, or a braced list in `graph_tests!`; the mechanics are in [the README](../src/tests/README.md#sources-several-inputs-one-reference).

- **No looser tolerance for a source that nearly matches.** Sharing the reference *is* the assertion, so there is deliberately no per-source `ssim`.
- **A source that can't agree isn't dropped, it moves down a rung.** Give it a sibling test whose subject is narrowed to what it can express, so the format keeps its coverage. `model/core/unit_cube` (geometry: glTF, PLY, STL) and `unit_cube_material` (colored: OBJ and glTF, the two that carry a material) are that ladder.
- **Don't author around an importer bug to make a source agree - keep the input, in `failing/`.** When a source disagrees, first ask whether the input is really the problem. OBJ renders darker at the geometry level because assimp fabricates a grey material for a file that declares none; an `mtl` saying "white" turns the test green and buries that. Deleting the OBJ buries it just as well, only quietly - so it became `model/failing/unit_cube_obj`, the same cube framed the same way, its reference holding the wrong-but-current darker render. It *passes*, and that's fine: for the model kind a reference is a regression baseline, not a correctness claim, and `failing/` is what records that we know it isn't right yet. Done means it renders like `core/unit_cube`'s reference, which is a comparison by eye, not a red line.
- **Every key a variant overrides must exist in every source** - a source ignoring one would render two variants identically against two different references. A variable a single source declares privately is fine, as long as no config names it.

## Groups, and keeping the slow ones out of the loop

A group is the single folder level between the kind and the test (`atomic`, `renderer_3d`, `text`, `core`, ...). Two names carry meaning - `failing` (skipped in code until a `--group`/`--test` targets it) and `_extras`/`_extras_<something>` (correct but slow, a naming convention with no framework behavior). The README section on [groups](../src/tests/README.md#groups-with-a-meaning-failing-and-_extras) has the reasoning; what matters while working is the habit:

```bash
cargo run -p tests -- --ignore-group "_extras*"
```

Today that skips the model kind's `_extras_with_refs` / `_extras_with_no_refs`, worth about 4 minutes. CI runs the bare command and covers them.

## Authoring a graph test

- **A graph test's `test()` reads as prose** - build the feature, set the output, in ~15 lines. Vertex data, attachment plumbing and shader constants live in file-local helpers *below* it (`fn cube_mesh() -> (Vec<f32>, Vec<u32>)`, `fn triangle(color, offset)`); `renderer_3d/gbuffer/mod.rs` is the reference shape. **Test helpers are never shared between test files** - a test must be readable in one file, and that is worth three copies of a cube mesh. The rule bans a *shared test-helper module*, not the observation that led you there: when several tests keep rebuilding the same cluster and it turns out to be a generic thing the compiler should own, promote it into `compiler` as a real node or helper (`DtnConstantSampler`, `flat_color_fallback`) and let the tests call it. That is production code the tests use, not a helper they share - the test still reads in one file, and every other caller gets it too. A test also contains only what its picture needs: no blend state, index buffer or clear color the feature under test doesn't exercise (a blend state on an opaque triangle is invisible, so it reads as meaningful when it isn't). Each file opens with a `//!` doc saying what the test proves and why the picture looks the way it does.
- **Write both an atomic test and a real-life one - and keep the atomic one atomic.** An atomic test brings in a node other than the one under test *only* when the test cannot function without it: `text/text_template` feeds itself `DtnConstant<StringValue>`s rather than routing floats through `DtnFloatToText`, and `text/float_to_text_shortest` is a graph of exactly one node. But the mixed test is wanted *as well*, not instead - `text/formatted_message` is the arrangement the nodes exist for, and only it can show they compose. `math/math_expression` is the legitimate exception to the first bit: a Float output cannot be snapshotted at all without a formatting node.
  - **The two tiers do not need to be separate folders, and preferably aren't.** A group named for a subject area (`text/`, `math/`) holds both side by side - the group is the subject, not the tier. `atomic/` and `renderer_3d/` predate that and split by tier instead; prefer the subject-area shape for a new group.
- **A node's constructor config gets one test per configuration - all of them, and never one test that joins several.** A variant only overrides *variables*, so it cannot reach config baked at construction: each setting is its own test, because each is its own behaviour to assert. `atomic/resize_image` / `resize_image_fixed` and `text/float_to_text_shortest` / `float_to_text_decimals` are those pairs - note neither format gets to be the bare `float_to_text`, since neither is privileged. Don't instead instantiate the node once per setting and add a node to join the results into one output - that couples an atomic test to a node it isn't about (see above).
- **Make the picture prove the feature, not merely display it.** Draw the geometry that *would* look wrong if the feature were broken: `depth_buffer` draws the far triangle **second**, so painter's order alone cannot produce the correct image. A test that would still pass with the feature disabled is not testing it.
- **A comparison test varies exactly one thing.** `depth_buffer`'s three panels share every setting but the `DepthStencilState` field under test, so the picture isolates the variable. Two panels differing in two ways prove neither.

## Text snapshots, for the nodes that draw nothing

A test's graph outputs **either one Image or one String**. The runner reads which off the root node's output pin before compiling anything, so a test declares nothing: output a String and it is snapshotted as `.txt` beside where the `.png` would go, and compared **exactly**. That is how a node with no picture gets end-to-end coverage - `DtnMathExpression`, and later the damping and interpolation nodes.

- **The graph formats its own text.** The runner never turns a value into a string on a test's behalf. Feed a float through `DtnFloatToText`, which owns the spelling (`FloatTextFormat::Shortest` or `Decimals(n)`), and assemble several with `DtnTextTemplate`. When a test needs a value type no conversion node covers yet, write that node - it is one a user will want anyway.
- **A text test has no render size and no SSIM.** There is nothing being rendered, so a `Source::RenderSize` anywhere in the graph is an error, and a variant declaring `width`, `height` or `ssim` is rejected rather than ignored.

## json parametrization

Any test folder can hold a `config.json5` listing variants, each getting its own reference image - every field is documented in [the README](../src/tests/README.md#custom-test-configuration-configjson5). One rule about using it:

**Don't declare `width`/`height` without a reason.** The shared 128x96 default is the right size for almost everything, and a resolution copied from somewhere else (an upstream reference render, say) is not a size *we* chose. When a test genuinely needs one, say why in a comment - `core/metal_rough_spheres`, `atomic/resize_image` and `compute/write_gradient` are the ones that do.

## The loop

1. Create the smallest test that exercises the feature (the README's "Adding a Graph Test" walks through it).
2. Iterate and look at the output. To see it bigger without editing any committed file:
   - `cargo run -p tests -- --test <name> --preview 1920x1080` renders at an exact size - the usual one.
   - `cargo run -p tests -- --test <name> --preview *2.5` to scale up while preserving the aspect ratio, for the few tests where aspect ratio matters
   - Either way the render lands in `tmp/` and nothing gets compared or written to refs. Drop the flag and you're back to normal - nothing to undo.
3. Once it looks right, run with `--create-refs` to lock in the reference image at the default (low) resolution.
4. Commit the test and its reference PNG.
5. Now wire the feature into the editor.

## Reference images

- **Interpret failures as judgment calls** - when a test breaks, decide whether the change is intended or a regression. Weigh both options seriously. Ask the user whenever there is the slightest doubt before updating reference images.
- **A test that differs between CI's GPUs is a shader to make deterministic, not a reference to refresh** - see "Writing shaders that render the same on every GPU" in `guidelines/glsl.md`.
- **ISF snapshot tests are reference-matched, not arbitrary** - Coollab must visually match the reference ISF implementation. Visible image diffs are regressions, never reference updates. Only sub-perceptual changes (a handful of pixels with near-zero channel difference) are acceptable, and even those must be surfaced to the user before refreshing the ref
- **Model refs are ours, and are mostly only a regression baseline.** `refs/` holds what our 3D renderer currently produces, flaws included, so a model test going red means "something moved", not "we got it wrong". The renders we are *aiming* at are the upstream Khronos ones in `refs-gltf/`, compared on demand with `--refs-override` ([how it works](../src/tests/README.md#comparing-against-a-foreign-reference-set)). The exception is a test that has **graduated** - its render matched upstream exactly, so its upstream image was deleted and `refs/` now holds a validated-correct baseline. Nothing marks those in `refs/`; the record is that `refs-gltf/` has no image for a test whose group says upstream ships one.
- **A green line in a `--refs-override refs-gltf` run is a chore, not just good news.** It means our render now matches that upstream image, so the test graduates - which is two steps, not one: `git rm` the image from `refs-gltf/`, **and** `cargo run -p tests -- --update-refs --test <test>` so `refs/` holds the render that matched rather than the older wrong one it was created from. Skipping the second step leaves a "validated" baseline that was never validated. (`--create-refs` won't do it - it leaves existing files alone.) A frame `refs-gltf/` has no image for is skipped and counted, never failed, so the folder is free to shrink to the work remaining.
  - **The web ISF implementation (editor.isf.video / interactive-shader-format-js) has known rendering bugs** - don't treat it as authoritative where they apply; desktop VVISF (VDMX / mac ISF Editor app) is the reference of last resort. Known bugs: (1) regex macro expansion truncates `IMG_PIXEL(img, vec2(a, b))` at the inner comma into the broadcast `vec2(a)` - hoist the coord into a variable to compare (`vec2 c = ...; IMG_PIXEL(img, c)`); (2) `IMG_PIXEL` divides the coord by RENDERSIZE instead of the image's own size, wrong for inputs whose size differs from the render (its own `IMG_NORM_PIXEL` path contradicts it); (3) `"FLOAT": true` buffers are silently disabled ("float buffers have a lot of problems in webgl"), so feedback accumulation is quantized to 8 bits there.

## Don't forget unit tests

The snapshot proves the whole thing renders right, but it won't tell you which helper broke when it doesn't. So alongside the snapshot, you should still add some unit tests for the fiddly bits - a parser, a math routine, an edge case. `guidelines/GENERAL.md`'s "Add many unit tests, but only for non-trivial logic" is the guide for what's actually worth covering.

The editor's own tests - a headless `TestEditor` driven with commands, clicks and keys, asserting logical state rather than images - follow different rules: see "Testing the editor" in `guidelines/editor.md`.

## Gotchas

- **A test `Kind`'s `#[strum(serialize = "...")]` string and a test's group are directory levels of `refs/`** - refs live at `refs/<kind>/<group>/<test>[-<variant>].{png,txt}` (and both are still baked into every flat `tmp/` filename). So renaming either means `git mv`-ing the matching refs *folder* in the same commit; the runner reports the un-moved ones as orphans rather than failing silently. Rename freely - just do the `git mv`. The serialize string is also the `--kind` CLI filter value, so update the docs that quote it. Moving a test between groups (out of `failing`, in or out of an `_extras*`) moves its refs the same way.
  - **A multi-frame or multi-variant test has no bare `<name>.png` to move**, so a `git mv refs/.../<name>.png` written per test aborts on it - and `git mv` fails the *whole* invocation on one bad source, silently leaving the good ones behind. Move a group's refs with one `git mv refs/<kind>/<old>/ refs/<kind>/<new>/` on the folder, or glob `<name>-*` alongside `<name>.png` and let the shell drop what doesn't exist.
- **An imported shader's `DESCRIPTION` reads `"<why it earns a place as a test> // <the upstream description>"`** - deliberate, not our porting notes leaking into someone else's text, and used in ~19 files (`rgb_display.fs`: `"Global variables computed from a uniform // Your shader description"`). It puts the reason the shader is in the suite where you find it - in the shader - so don't strip the prefix, and add one when importing.
- **ISF's JSON header has no `LICENSE` key** - the schema rejects it (the editor flags it, and it is not in the spec). An imported shader's license goes in `CREDIT` (`"pschroen (MIT). Converted from ..."`) or in a plain comment below the header, which is also where a license that requires retaining its notice - gl-transitions ships a BSD-3 shader - must keep the full text.
- **A folder test and a flat test produce the same reference path** - a test's identity is its name and its group, and a self-named folder contributes neither, so `renderer_3d/foo/mod.rs` and `renderer_3d/foo.rs` both give `refs/graph/renderer_3d/foo.png`. Turning a test into a folder (or collapsing one back once its `.wgsl` files are trivial enough to inline as consts) therefore needs no ref rename at all.
- **Test names must be snake_case, and that now means folder names too.** The check runs on the test's name, so a folder like `box _with _spaces` is rejected. Assets inside it are unconstrained - which is where the space / unicode URI coverage of `box_with_spaces` and `unicode_test` actually lives, in the file names the glTF references.

## See also

- [src/tests/README.md](../src/tests/README.md) - **the single home for the mechanics**: the directory layout, every CLI flag, each `config.json5` field, reference naming, the group conventions, benchmark output. This file covers only the judgment calls on top of them, and links there rather than restating.
- `post-mortems/29-Snapshot Test Infrastructure.md` and `post-mortems/80-Runtime Graph Snapshot Tests.md` - the design of the runner and the IrGraph extension.
