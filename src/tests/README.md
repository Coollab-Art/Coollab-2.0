# Snapshot Tests

Renders ISF shaders, 3D models, Rust-defined data graphs and projects of Coollab's own formats, then compares the output against committed references to catch regressions. Usually that output is an image compared by SSIM; a graph that produces a string instead is snapshotted as text, and one producing a Table as a CSV, both compared exactly, which is how nodes that draw nothing get covered (see *What a Test Produces*). A checked test asserts properties of what its graph gives instead, where no reference can hold the right answer (see *Checked tests*).

For the development workflow this enables (build a feature here first, then integrate it into the editor) and the rules a test should follow, see [guidelines/testing.md](../../guidelines/testing.md).

Design rationale: [29-Snapshot Test Infrastructure.md](../../post-mortems/29-Snapshot%20Test%20Infrastructure.md), [77-CI Tests and Release Builds.md](../../post-mortems/77-CI%20Tests%20and%20Release%20Builds.md), and [80-Runtime Graph Snapshot Tests.md](../../post-mortems/80-Runtime%20Graph%20Snapshot%20Tests.md) (the runtime-graph extension).

## Quick Start

- For the list of all commands, run `cargo run -p tests -- --help`
- To filter which tests run, use `--kind`, `--group`, `--test`, `--ignore-kind`, `--ignore-group`, `--ignore-test`.

```bash
# Run all tests. This is what CI runs.
cargo run -p tests

# The everyday loop: all of it minus the slow `_extras` groups (see below)
cargo run -p tests -- --ignore-group "_extras*"

# Update reference images (after intentional visual changes)
cargo run -p tests -- --update-refs

# Create references only for new tests that don't have one yet
cargo run -p tests -- --create-refs

# Preview while developing: render bigger into tmp/ for eyeballing.
cargo run -p tests -- --preview 1920x1080   # exact size
cargo run -p tests -- --preview *2.5          # N times its own size (keeps aspect ratio)

# Benchmark: every test timed, phase by phase, in an optimized build (see Benchmark)
cargo bench -p tests -- --group atomic --out ../private/benchmarks/before
cargo bench -p tests -- --group atomic --compare ../private/benchmarks/before

# Time every timing scope (op, task slice, compile phase) while the tests run:
# statistics per scope and thread, and a Chrome trace (guidelines/profiling.md)
cargo run -p tests -- --group atomic --scope-timings-out scope_timings.json --trace-out trace.json

# Compare against a foreign reference set instead of refs/ (see below)
cargo run -p tests -- --refs-override refs-gltf --group core

# Verbose output (prints each passing test)
cargo run -p tests -- --verbose

# On another GPU than the default, picked by a part of its adapter's name: here WARP, the
# software GPU CI's Windows tests render on, to reproduce a failure only CI shows
WGPU_ADAPTER_NAME="basic render" cargo run -p tests -- --test pile_settles

# Each compared frame in a RenderDoc capture, one per frame (guidelines/profiling.md)
"C:/Program Files/RenderDoc/renderdoccmd.exe" capture -c captures/state -w target/debug/tests.exe --test state_difference --capture

# What the runtime counted making each frame: copies, uploads, ops run (see `counters`)
cargo run -p tests -- --group atomic --print-counters

# Each test on an empty cache store. By default all tests share one, which checks on
# every run that a cache hit never changes a pixel: --isolated bisects a failure that
# depends on which tests ran before
cargo run -p tests -- --group atomic --isolated

# Each group's memory, verified against budgets.toml as CI does (see Budgets)
cargo bench -p tests --profile dev -- --memory-only --group atomic

# Dump the graph as mermaid, into tmp/<ref name>.mermaid. It expands the node into
# IR and boxes the IrNodes by the composite they came from; the optional depth
# limits how deep those boxes nest (no value = unlimited). --graph-ignore drops
# entries by `IrNode` variant name or by composite name, and defaults to
# "Constant, StoredRead, Parameter, OrbitCamera" - pass it empty to keep them.
cargo run -p tests -- --test box_textured --graph
cargo run -p tests -- --test box_textured --graph 2 --graph-ignore Constant
```

## Directory Structure

Each test *kind* lives in its own `src/<kind>_tests/` folder exposing a single `pub fn tests() -> Result<Vec<TestDef>>`, and registers itself as a `Kind` variant in `test_kind.rs`. Adding a new one (Lua, Python, ...) is a few local steps - see the "How to set up the test" section of [guidelines/testing.md](../../guidelines/testing.md).

Every test is exactly three levels deep - `src/<kind>_tests/<group>/<test>` - and is either **one file**, keeping its own name, or **a folder named after the test** whose entry file and config use fixed names:

```
src/isf_tests/
  isf_test_image.png              what every image input is fed
  atomic/
    voronoi.fs                    one file -> stays flat
    img_size/                     several files -> a folder
      shader.fs
      config.json5
  transition/
    film_burn/
      shader.fs
      config.json5
```

A transition's "to" image (an ISF's `endImage`) is the one exception to `isf_test_image.png`: it is fed `test-images/test_pattern_horizontal.png` instead, so a transition has two distinguishable images to blend. See `test_image_for` in `src/isf_tests/mod.rs`.

A folder may hold **several entry files**, differing only by extension. Those are not several tests - they are several *sources* of the one test, rendered against a single shared reference so that they must agree (see *Sources* below).

| kind      | entry file inside a test folder                        |
| --------- | ------------------------------------------------------ |
| isf       | `shader.fs` (+ `shader.vs` for a custom vertex shader) |
| graph     | `mod.rs`                                               |
| coollab   | `mod.rs`, beside the ISFs and CSVs its scenes read     |
| model     | `model.gltf` / `model.glb` / `model.<ext>`             |
| *all*     | `config.json5` for the variants                        |

Companion assets keep descriptive names and may sit in a subfolder when upstream ships them that way. `src/test_discovery.rs` enforces the layout and errors rather than silently skipping a test - a stray `*.json5` in a group folder, a wrong-named entry file, a test nested inside a test.

The `test_pattern_*.png` inputs are generated by the `test-pattern-generator` crate (`cargo run -p test-pattern-generator` from `src/`); rerun it and commit the PNGs whenever the pattern design changes.

## Sources: several inputs, one reference

A test has two independent axes:

- **variants** - the same graph with different parameters. They *must* differ, so each gets its own reference (see *Custom Test Configuration*).
- **sources** - different graphs expected to produce the *same* image. They *must* agree, so they share the variant's reference.

Sources are how equivalence gets asserted rather than asserted-in-a-comment: the same model exported to glTF, PLY and STL (`model/core/unit_cube`), or the same picture reached through `HirLoadFile`, `HirEmbeddedFile` and a path read from the value store (`graph/atomic/load_image`). Declare them by dropping several entry files in the test folder (file-based kinds - the source is named after the extension), or with a braced list in `graph_tests!` (see *Adding a Graph Test*).

The sharing is structural: a source cannot declare a reference of its own, and there is no per-source tolerance. A source that legitimately can't match is not a source of that test - it belongs to a sibling test whose subject is narrowed to what it *can* express, so the format keeps its coverage. `unit_cube` and `unit_cube_material` are that ladder: PLY and STL carry no material, so the colored cube is a separate test, with OBJ and glTF as its sources.

What that rule is *not* is licence to edit an input until it agrees. OBJ sits out `unit_cube` because assimp fabricates a grey material for a file declaring none, and an `mtl` saying "white" would turn the test green while burying the bug (`TODO(3D)` in `compiler`'s `model_parsing/assimp.rs`). The input is kept as `model/failing/unit_cube_obj`, whose reference holds the wrong-but-current darker render - so it passes, and `failing/` is what records that we know it isn't right.

Two consequences worth knowing:

- **Every input a variant names must exist in every source** (a name the root has no input or role of is a hard error). A source that ignored one would render two variants identically while they are compared against two different references. A value a *single* source reads privately is fine - just keep it out of the root's inputs and out of `config.json5`, the way `load_image`'s `test_from_stored_value` does.
- **In the write modes only the first source writes** the shared reference; the others are immediately compared against what it wrote, so `--update-refs` reports a disagreement between sources rather than silently keeping whichever ran last. A frame `--create-refs` skips because it already has a usable reference is skipped for *every* source, so no source is ever compared against a reference the run did not itself write.

Output lines and `tmp/` files name the source (`model/core/unit_cube-obj`) so a failure says which one broke; references never do.

## Adding an ISF Test

1. Place your `.fs` file in a group under `src/isf_tests/`, chosen by what the shader consumes: `atomic/` probes one ISF feature; `generator/` takes no image input; `post_process/` takes one (`inputImage`, `iChannel0`, ...); `transition/` takes the `startImage` + `endImage` + `progress` trio. If it needs a `.vs`, a `config.json5` or its own image, make it a folder named after the test and use the fixed names above.
2. Run `cargo run -p tests -- --create-refs` to generate its reference image.
3. Commit the shader and the new reference PNG(s).

## Adding a Model Test

1. Create `src/model_tests/<group>/<test_name>/` and drop the model in as `model.gltf` / `model.glb`, keeping its `.bin`, textures and `LICENSE.md` beside it under their own names. Groups: `core/` for the dozen that run in the everyday loop, `_extras_with_refs/` / `_extras_with_no_refs/` for the rest of the Khronos suite (split by whether upstream ships a reference render). To assert that the importer lands on the same mesh whichever format it read, drop the *same* model in several times - `model.obj`, `model.ply`, ... - and they become sources of the one test (see *Sources*).
2. Add a `config.json5` framing the camera - `distance` from the `target` (`[x, y, z]`), `azimuth` (degrees, from -Y towards +X, `Z` up) and `elevation` (degrees above the horizon).
3. `cargo run -p tests -- --create-refs --test <test_name>`, then commit the folder and the PNG.

## Adding a Graph Test

A graph test is a Rust function that hand-builds a `HirGraph` and returns it as
an erased node, with no ISF in the loop. Use one when you want to exercise a
runtime node (or combination of nodes) that isn't reachable via an ISF
shader - e.g. `LoadImage`, `ResizeImage`, video / audio / NDI nodes.

1. Pick a group: `atomic/` for tests that exercise one node in
   isolation, `renderer_3d/` for GPU-pipeline features (passes, depth,
   attachments, instancing, bind groups), `compute/` for compute passes. A
   group named for a *subject area* (`text/`, `math/`) is the shape to prefer
   for a new one: it holds both the isolated tests and the combined ones, so
   the tier stops being a directory (see
   [guidelines/testing.md](../../guidelines/testing.md)).
2. Create `src/graph_tests/<group>/<test_name>.rs` (snake_case file
   name - it becomes the test name globally), or
   `src/graph_tests/<group>/<test_name>/mod.rs` once it needs a second file
   (a `config.json5`, some `.wgsl`). The builder function inside
   is always named `test` - the path carries the identity, so the
   function name itself adds no information. Keep `test()` readable as prose
   and push vertex data / attachment plumbing into file-local helpers below it
   (`guidelines/GENERAL.md`'s Testing section states the rule;
   `renderer_3d/gbuffer/mod.rs` is the reference shape). Template:

   ```rust
   use crate::Result;
   use compiler::ir::*;

   pub fn test() -> Result<Box<dyn ErasedHirNode>> {
       let mut graph = HirGraph::new();
       // …add nodes (graph.add_node(...)), set output…
       Ok(Box::new(graph))
   }
   ```

   A test returns its root *node*, which the runner puts through `ir::compile`
   as one compilation unit - so the node's pins and outputs are the test's
   signature, exactly like a gated container's body.

3. Add `<test_name>` to the `graph_tests!(...)` list in the group's
   `mod.rs`. The macro emits the `mod` declaration AND the spec for you,
   and works the same whether the test is a file or a folder.

   To declare several *sources* instead - graphs built differently that must
   render the same image (see *Sources*) - list their builders in braces. Those
   are named `test_<source>` rather than `test`, which keeps every graph-test
   entry point findable by one pattern, and the source is that suffix:

   ```rust
   graph_tests!(resize_image, load_image { test_load_file, test_embedded_file });
   ```

4. Run `cargo run -p tests -- --create-refs --test <test_name>` to generate
   the reference PNG.
5. Commit the `.rs` file and the reference PNG.

### Parametrizing with the root's inputs

For tests that need to exercise many combinations of the same graph (e.g.
resize placements), declare the parameters as inputs of the test's root graph,
each with its default, and let a JSON5 config give them per variant. The graph
is built **once** and reused for every variant; each variant differs only by
the arguments the driver gives its root (so the build function takes no
arguments - see `atomic/resize_image/mod.rs`). An input's default is what the
driver gives when a variant names none, and its editing spec how its JSON
reads (an enum by label, among its options, or by value).

```rust
pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let placement = graph.add_parameter_with_default::<DtyResizePlacement>(
        "placement",
        ResizePlacement::Fit.to_value(),
        ResizePlacement::editing_spec(),
    );
    // …wire `placement` into the node under test…
    Ok(Box::new(graph))
}
```

```json5
// config.json5 - inside the test's folder, beside its mod.rs
[
    { name: "fit",     inputs: { placement: "Fit"     } },
    { name: "stretch", inputs: { placement: "Stretch" } },
]
```

This mirrors the ISF model where one shader has multiple variants via
JSON5. Each entry produces its own reference image.

## Adding a Coollab-format Test

A Coollab-format test exercises one of Coollab's own scene formats - the node
graph (`graph/`), the built-in scenes (`built_in/`), the table (`table/`) - the
way a user's project runs it: its builder returns a `coollab_tests::Project`,
which the kind builds as the editor's preview does (`build_preview_graph`).

1. Create `src/coollab_tests/<group>/<test_name>/mod.rs` exposing
   `pub fn test() -> Result<Project>`, or `test_<source>` builders for several
   sources (`table/words` reads one Table authored and from a CSV). A
   `Project` is:
   - `graph`, the graph scene shown, as a `UiGraph`, the form the editor
     flattens its document into;
   - `shown`, the UiNode the preview shows: an Output, or any other UiNode -
     the only way to show a Table, which no Output holds yet;
   - `scenes`, what the UiNodes run, each from the source a project copies:
     an ISF or a CSV beside the test, read with `CopySource::read`; a built-in
     scene by its id (with the ones only tests place, `test.*`); an
     `AuthoredTable`'s `source`; another `GraphScene`;
   - `authored`, what the editor writes into the simulation from its
     document: the values set on pins left unwired and on Value and Input
     UiNodes (by their `ValueKey`), the cells of authored tables. A value no
     compiled read declares is an error.
2. Add `<test_name>` to the `coollab_tests!(...)` list in the group's `mod.rs`.
3. `cargo run -p tests -- --create-refs --test <test_name>`, then judge the
   reference and commit it with the folder.

### The test library

`library/` is laid out as a library folder, for what a test needs as the library holds it rather than as a file beside the test: modules, which a Brick imports from its library's `Modules/`. It is read as the package `coollab`, standing in for the shipped library: it holds `coollab::shapes`, which imports `coollab::geometry`, and Bricks importing them, in `Bricks/`; `library-edited/` holds the second version of `coollab::geometry`, at its place in the library, for a test editing it. Never shipped. Used by `coollab_tests/bricks/ring_of_diamonds` and by the editor's `ui_costs` tests.

## Custom Test Configuration (`config.json5`)

Any kind's test can carry a `config.json5` inside its folder (a test with
variants has two files, so it is always a folder). The file contains an array of
variants:

```json5
[
    {
        name: "high_res",
        inputs: {
            render_size: [256, 192],
            speed: 2.5,
            color: [1.0, 0.0, 0.0, 1.0],
            enabled: true,
        },
        clock: { start_time: 2.5, frames: [0, 10, 50] },
    },
    { clock: { frames: [0] } },
]
```

`schema.json5` describes these fields for VS Code, which validates every `config.json5` against it (`.vscode/settings.json`). A unit test fails when its field names or counters part from `test_definition/variant.rs`'s; a field's type or meaning changed there is changed in the schema by hand.

All fields are optional:

- `name`: descriptive variant name used in the reference image filename (see
  *Reference Image Naming* below). Without it the runner falls back to
  `variant{idx}`.
- `inputs`: the arguments the driver gives the test's root, each by its slot id
  (`test_inputs.rs`). What a variant leaves out, the driver fills.
  - **The root's own inputs**: an ISF's inputs, by slot id (its `NAME`,
    normalized: `inputImage` is `input_image`), the camera of a model test
    (`distance`, `azimuth`, `elevation`, `target`, ...), a graph test's parameters (see *Parametrizing*
    above). Left out, an input takes its default. An angle is written in degrees.
  - **The inherited roles the root reads**: `render_size: [width, height]`
    (default 128x96; given only to a root reading it - one rendering an image,
    or any graph reading its render size, whatever it outputs - and rejected
    where the root reads none, as any input it does not take), `current_date: [year, month, day, seconds since
    midnight]` (default 2026-01-15 at noon, so no render depends on the
    machine's clock), even `current_time` (in seconds), which then holds on
    every frame. Left out, a role follows the `clock`, or the driver's fixed
    values.

  A name the root has no input or role of is a hard error, and it has to match
  in *every* source (see *Sources*).
- `inputs_at`: the root's own inputs set on a frame, by frame, over `inputs`:
  `{ "30": { selection: "column 1" } }`. Each holds from that frame on, until a
  later frame sets it again: how a test changes an input during its run (a
  Switcher's selection, `graph_tests/switcher/transition`). Only the root's own
  inputs, never a role, which the driver gives on every frame; a compared
  variant's frames reach the last frame it sets inputs on.
- `clock`: how the driver runs time, which is no input: `start_time` (the time
  of frame 0, in seconds, default 0), `timestep` (how far each frame moves it,
  in seconds, default 1/60), and `frames`, which frames to capture and compare
  (default `[0]`; not on a checked test, whose check chooses its frames). Frame `n` runs at `start_time + n * timestep`, its
  `frame_delta` 0 on frame 0 and a timestep after, its `frame_index` `n`.
- `ssim`: minimum SSIM score for this variant to pass (default: 0.98). Loosen it
  for a variant whose render legitimately drifts across platforms in a way SSIM
  over-penalizes while staying imperceptible (e.g. `multi_pass_gaussian_blur`).
  Rejected on a text or table test, which is compared exactly, and on a checked
  test, which compares nothing.
- `counters` (not on a checked test): what the runtime must count while it makes a frame (its readback
  left out), by frame: `{ "5": { OpsExecuted: 0 } }`. The names are
  `runtime::Counter`'s variants (`counters.rs`), and a counter left out is not
  checked. A variant declaring any
  runs on an empty cache store, so its counts never depend on the tests before
  it; a count that differs fails the frame, naming the op kinds that counted.
  `--print-counters` prints what every frame counted (each variant then runs on
  an empty store). When to declare one: `guidelines/testing.md`.
- `soak` (not on a checked test): makes the frames before each of `clock.frames` a soak - `every` frames, a
  cycle begins, giving the next of its `inputs` (over the variant's own, with no
  `render_size`) and of its `sizes` (`{ width, height }`, rejected where the root
  reads no render size), and restarting the
  simulation with `restart: true` - and
  fails when anything the runtime holds (its GPU objects and their bytes, its
  cache store's entries and bytes) peaks higher in the soak's second half than
  in its first. A soak runs on an empty cache store.
  Soaks live in the `_extras_soak` groups: minutes each, so out of the everyday
  run.

## What a Test Produces

A test's graph outputs **exactly one Image, one String, one Event or one Table**, and which
one decides everything downstream. The runner reads it off the root node's output
pin *before* expanding or compiling, so no test declares it:

| Output | Reference | Compared |
|---|---|---|
| `Image` | `.png` | SSIM, against `ssim` |
| `String` | `.txt` | exact equality |
| `Table`, or one column | `.csv` | exact equality |
| `Event` | `.txt`, `triggered` or `untriggered` | exact equality |

An output read back (`HirReadBack`) is an option of one of them, which the runner reads as what it holds; on a frame it reads, an option holding nothing fails the frame, its readback not landed.

The render size goes by what the root reads, not by what it outputs: a root reading it - every image test, and a graph of any output reading its render size - renders at the variant's, `--preview`'s, or 128x96; a root reading none is given none.

A string test is how a node that draws nothing gets covered. Its graph formats
its own text: `HirFloatToText` spells a float (`Shortest` or `Decimals(n)`) and
`HirTextTemplate` assembles several with `{name}` placeholders. See
`graph_tests/text/` and `graph_tests/math/`.

An event test is how what fires on one frame gets covered, a pool's `finished` among them: no graph turns an Event into text, so the runner writes whether it fired that frame. Its frames are the ones around the frame it should fire on (`graph_tests/particles/finishing`).

A table test is how the table operations get covered: no graph can format a
Table into a string, so the runner writes it as a CSV (`run_tests/table_csv.rs`),
a column per member headed by its id - or a lone column headed by the root's
output name, `output` - each cell spelled as a table authored in an app holds
it: a number as Rust prints it, a vector's components separated by spaces. See
`coollab_tests/built_in/`.

Any other output shape is an error naming the three allowed ones.

A **checked test** produces nothing compared, and so has no reference and no output-shape rule: its check asserts on what its graph gives instead (see *Checked tests*).

A test that **panics** fails only what panicked, with the panic's message - a source, in its builder or its compilation; a variant, in a frame or its check, the results of its frames before kept - and the run goes on, what comes next on a fresh runtime and fresh task workers, so nothing the panic left half-done reaches it. A config that does not read fails only its own test, naming the key.

A test whose GPU lacks a feature or a limit it needs - subgroup operations, which the GPU sort and so every particle system reading neighbours run on - is **skipped**, with the reason, counted apart from the passed and the failed ones: the error carries `runtime::GpuFeatureMissing`. The skip follows what the GPU has, never where the tests run, so a CI machine whose GPU has the feature runs them. What a build of ours lacks fails instead: a DX12 build without DXC compiles no subgroup operation, whatever the GPU. The benchmark leaves such a test, and its group's totals, out.

## Checked tests

A frame whose right answer is a property rather than a picture gets a **checked test**: a chaotic simulation's late frame first, which every GPU's float precision sends somewhere else while the property holds on all of them (a pile settled in its box, its particles not overlapping, its mean height). A reference cannot hold such a frame, and a looser SSIM would hide the regressions it is there to catch. Design rationale: `334-Checked Tests.md`.

Its module exposes, beside its `test()` builder, `pub fn check(run: &mut CheckRun) -> Result<()>`, and its group lists it as `<name>(check)` in `graph_tests!`. The check drives the simulation itself: `run.advance_to(frame)` runs every frame up to that one and gives what the root output on it, each value by name - a Table's columns by their members' ids - and `run.counted()` what the runtime counted making it. The runner reads nothing back for it: what the check asserts on, the graph reads back itself (`graph_tests::particles::read_back_particles`, a bare `HirReadBack`), and the runner reads the option it gives as what it holds, an option holding nothing failing the frame. A check fails through `verify!(condition, "what was measured, and what was expected", ..)`, which returns the error.

- Every source and variant runs the check, in every mode: `--update-refs` writes nothing for it, `--preview` writes each frame's columns into `tmp/` as a CSV, to measure what bounds to give.
- A variant may give inputs and a render size, never `clock.frames`, `ssim`, `counters` nor `soak`: the check chooses its frames and reads the counters itself. Its config is read as a checked variant's, which has none of these keys, so one of them fails the test, naming it. It runs on the cache store the tests before left, its frames warm from its own earlier ones.
- Each bound says, in a comment, what it was measured at and why the margin. Measure on at least two GPUs (`WGPU_ADAPTER_NAME="basic render"` picks WARP on Windows) before settling one.
- The image of the same scene keeps the frames that still match on every GPU, as a compared test beside it (`pile` and `pile_settles`).

The particle properties are in `particle_properties.rs`.

## Reference File Naming

Reference files mirror the tests' own layout:
`refs/{kind}/{group}/{test_name}[-{variant_id}][-frame{n}].{png,txt,csv}`, where:

- `{kind}` is the `Kind`'s `#[strum(serialize = "...")]` string and `{group}`
  the test's group folder, so renaming either - or moving a test between
  groups - is a `git mv` of the matching refs folder (or files). The runner
  reports the un-moved ones as orphans rather than failing silently.
- `-{variant_id}` is the variant's `name` (if set) or `variant{idx}` (if not), and is
  OMITTED when the test has exactly one variant AND that variant is unnamed.
- `-frame{n}` is OMITTED when the variant's `clock.frames` is `[0]` (the implicit
  single-frame default).

Whether a test is a file or a folder makes no difference here: a folder named
after its test contributes neither the name nor the group. Neither does the
*source*: every source of a test is compared against the same image, which is
what makes them assert their equivalence (see *Sources*).

Examples:

- `refs/graph/atomic/load_image.png` - single unnamed variant, single default frame.
- `refs/graph/atomic/resize_image-imghorizontal_fit_x.png` - named variant, single default frame.
- `refs/isf/generator/weird_worms-frame021.png` - single unnamed variant, multi-frame.
- `refs/isf/atomic/bool-variant0.png`, `refs/isf/atomic/bool-variant1.png` - multi-variant unnamed.
- `refs/graph/math/math_expression-half.txt` - a text snapshot; only the extension differs.
- `refs/coollab/built_in/sort.csv` - a table snapshot.

Output lines print the same path form, minus the extension:
`isf/generator/weird_worms-frame021` - plus `-{source}` after the test name when
the test has several, since the reference can't say which one produced the
frame. `tmp/` is deliberately **flat** for easy browsing, so its files fold the
kind and group into the name instead - up front, so the directory sorts by kind
and group:
`{kind}-{group}-{test_name}[-{source}][-{variant_id}][-frame{n}][-new|-reference].{png,txt,csv}`.

Every `.png`, `.txt` and `.csv` under `refs/` must be one some test asks for. A file that
isn't - left behind by a renamed or deleted test, group or variant - is an
**error** that stops the run, listing the offenders:

```
ERROR: '...\refs' holds 1 reference file(s) that no test asks for. [...]
  graph/renderer_3d/index_buffer.png
```

The check matches on the *stem*, since a test's extension is only knowable by
building its node - which this check deliberately doesn't do, one model import
being seconds of work. A test that switches between an image and a string has its
previous reference deleted when the new one is written.

Delete it, or `git mv` it to the path the test now expects. The check runs in
Compare mode only, since the write modes are how you repair a reference set, and
it is checked against **every** test rather than the filtered ones - so
`--group core` doesn't call every other group's references orphaned. Under
`--refs-override` the override folder is checked the same way.

## Groups with a meaning: `failing` and `_extras*`

A *group* is the single folder level between the kind and the test (`atomic`,
`renderer_3d`, `text`, `core`, ...). Two names mean something.

### `failing`

Tests that **do not pass yet**, in any kind - `src/isf_tests/failing/`,
`src/graph_tests/failing/`, ... They are **skipped by default** and only run
when a filter explicitly targets them:

```bash
cargo run -p tests -- --group failing        # only the failing tests
cargo run -p tests -- --test space_is_the_place
```

Periodically run `--group failing` to check whether any of them now pass (e.g. after implementing a missing feature), and move them out when they do.

A green line there is a strong hint, not the whole rule - a test can pass while still being wrong, because a reference records what we *currently* produce (for the model kind explicitly so, see *Comparing Against a Foreign Reference Set*). `model/failing/unit_cube_obj` is the case in point: it passes against a render we know is too dark, and is done when that image comes to match `model/core/unit_cube.png` by eye. Its `config.json5` says what "done" looks like - so should any other test that lands here green.

### `_extras`, `_extras_<something>`

Tests that are correct but **too slow to run every time** - today the model
kind's `_extras_with_refs` / `_extras_with_no_refs`, which add about 4 minutes to a
run, the graph kind's `_extras_soak` (see *Benchmark* for where that time actually goes - it isn't the
assets), and its `_extras_sort_at_scale` and `_extras_grid_at_scale`, work at the scale the benchmark times, heavy on a software GPU, as does the coollab kind's `_extras_bake_cost`, at 4K. This is a **naming convention only**: they run like any other group, and
you keep them out of the everyday loop yourself:

```bash
cargo run -p tests -- --ignore-group "_extras*"
```

The leading `_` earns its place twice. It makes **one** pattern enough, because
`*` matches the empty sequence: `_extras*` covers a bare `_extras/` (the common
case for a kind with nothing to subdivide) and every `_extras_<something>/` at
once, while a group has to opt in with the `_` - an unrelated `extraspecial`
is untouched. And it sorts these groups to the top of a directory listing, where
"not in the everyday run" is visible without reading this file.

`failing` gets no `_`, on purpose: it is never typed into a pattern. The
framework skips it by name and `--group failing` unlocks it, so a prefix would
buy it nothing while implying the `_` drives behavior.

Deliberately not automatic: forgetting to *exclude* costs you time, whereas a
group that skipped itself by default could quietly go stale - and a bare
`cargo run -p tests`, which is what CI runs, would stop meaning "everything
passed". Making them skip themselves would also need an exception for
`--update-refs` (which must refresh them, or their references rot) while
`failing` needs the opposite, and two opposite rules under one marker is what
settled it. See `151-Test Folder Layout.md`.

## Comparing Against a Foreign Reference Set

`--refs-override <DIR>` measures each frame against `DIR`'s image instead of
`refs/`. Its one use today is measuring how close the 3D renderer is to the
upstream Khronos renders in [refs-gltf/](refs-gltf/) (see `152-Model Reference Sets.md`):

```bash
cargo run -p tests -- --refs-override refs-gltf --group core --group _extras_with_refs --verbose
```

- **No fallback to `refs/`, and no error either**: a frame `DIR` holds no image for
  is *not part of this comparison*. It is skipped before rendering and counted as
  `not in the reference set`, which is neither a pass nor a failure and does not
  affect the exit code. `DIR` is expected to be partial.
- **That is how a test graduates**, in two steps. Every green line in an override
  run means "our render now matches this upstream image", so:

  ```bash
  git rm src/tests/refs-gltf/<the image>
  cargo run -p tests -- --update-refs --test <test>
  ```

  The second step is not optional: `refs/` still holds the render from *before* the
  renderer improved, so without it the baseline you're calling validated is the old
  wrong picture. (`--create-refs` won't do it - it leaves existing files alone.)
  What's left in `DIR` is exactly the work remaining, and the skip count tells you
  how much of the set the run covered.
- **The render size comes from the reference image**, since a foreign set was
  rendered at its own resolutions. That is what lets the model tests declare no
  size of their own.
- **Compare-mode only** - incompatible with `--update-refs`, `--create-refs` and
  `--preview`. It never writes anything.
- **Orphans in `DIR` are an error too**, exactly as in `refs/` (see *Reference
  Image Naming*), so a rename can't leave one behind unnoticed.

## Benchmark

`cargo bench -p tests` times every test - the same filters as the suite, a checked test's frames timed from frame 0 as a compared test's are, its check aside: what its graph costs a frame - in an optimized build, phase by phase:

- **compile**: building the node, expanding it and running codegen, once per source. For a model test, where the mesh and its textures are read off disk.
- **instantiate**: the simulation made, on an empty store.
- **cold first frame**: the first frame on an empty store, shaders and pipelines made included - what opening the test costs.
- **warm first frame**: a fresh simulation and its first frame on a store holding only device objects (`Runtime::keep_only_device_objects_in_cache`): every op that computes runs again, none that compiles. How expensive the graph is.
- **steady frame**: the frames after, as the app makes them: only what changed runs, so an animated test's time-dependent ops, and next to nothing for a static one.

Each frame phase is timed twice: on the CPU from the step until the frame is submitted - deciding, recording, and what it awaits: its jobs, and the GPU for a readback inside the pull - and on the GPU by its timestamps, where the device has them. The wait for the GPU to be done between two frames (`Runtime::wait_until_idle`) is timed by neither: it swings between runs by a factor of several with the GPU's clocks (`245-Frame Time Without the GPU Wait.md`). No readback: nothing is compared. The warm and steady phases repeat until their median is known to 2% (5 to 200 samples, `--phase-time-limit` seconds at most); compile, instantiate and the cold first frame are measured once. The warm first frame includes instantiating the simulation, which warms its constant ops. One discarded run first, so "cold" means cold for us, not for the driver.

Each test also reports its memory: the heap it needed at most (above what it started with, counted by `benchmark::CountingAllocator`, the bench binary's global allocator - the snapshot suite keeps the system's), the allocations a steady frame makes (close to none - a jump says something allocates per op per frame), the most VRAM the store held (from the descriptors of what it made, so the same on every machine), what the driver says it allocated and reserved, and the process's resident memory.

`--out DIR` writes every sample as JSON to `DIR/tests.json` (the editor's bench writes `DIR/editor.json` next to it, so both take the same folder; a relative path is resolved from `src/`); `--compare DIR` against such a folder prints the warm and steady frames that changed significantly, on the CPU or the GPU (Mann-Whitney U, p < 0.01) by at least 3% and 0.05 ms - the phases measured once have one sample, which no test can tell apart - and refuses a file from another machine or build profile. A flagged phase is measured again, and only a change the second measure confirms, in the same direction, is printed: comparing hundreds of phases flags a few by chance. `--ab OTHER_BENCH_EXE` is the fairest A/B: this binary and the other run test by test, one process each, alternating which goes first, so both see the same machine state. They are separate because a single total hides where a slow test spends its time: for the model kind we assumed reading hundreds of MB of glTF was the cost, and the split said otherwise (`152-Model Reference Sets.md`).

A laptop on battery or in a power-saving mode runs 20% slower or more: the benchmark warns, records the power state in its JSON, and refuses to check or record timing budgets there.

### Budgets

`budgets.toml` holds, per group, a budget for the totals of its tests: a value and a tolerance above it. Growth over versions must be a deliberate act, never drift nobody noticed. A group is verified only when all of its tests ran and none failed; a group over budget is measured again, and only one still over fails the run. A total more than 10% under its budget prints that `--update-budgets` can lower it - lower it in the same session, so the headroom an optimization freed never absorbs later growth.

- **Memory** (heap peak, allocations per steady frame, tracked VRAM), per platform (OS, GPU backend, build profile): `--memory-only` measures memory alone - no timing repetitions, no dry run - and verifies these. CI runs it in debug after the snapshot tests, and prints the table to paste for a group it has no budget for.
- **Timings** (cold, warm and steady frames, on the CPU and the GPU), per machine and build profile: `cargo bench -p tests -- --verify-budgets` verifies these, on the machine that recorded them. A timing past its budget's tolerance (50% at the least, `TIMING_DRIFT`) is only reported as drifted; what fails is a timing past its ceiling, `[ceilings.<group>]` at the top of the file: the most we call tolerable, the same on every machine, written by hand and never recorded (`293-Timing Ceilings.md`). The suite's groups have none yet: their totals stand for no single thing a user waits on.

A group with no budget yet in a section prints the table it would record, and fails nothing. `--update-budgets` records every group that fully ran as its budget, for this platform or machine - measuring, or with `--from DIR` from the report an earlier `--out DIR` run wrote, for that run's machine and build profile. It keeps a budget measured higher, unless `--allow-raise`: when one goes up, the commit message says why ("+8 MB: the conflicts window keeps both versions"), so every increase is a decision someone can find in `git log`. When CI's GPU driver changes, its heap numbers can move with no change of ours: record the new ones it printed.

