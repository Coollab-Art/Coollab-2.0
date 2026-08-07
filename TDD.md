# TDD Workflow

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

## Don't forget unit tests

The snapshot proves the whole thing renders right, but it won't tell you which helper broke when it doesn't. So alongside the snapshot, you should still add some unit tests for the fiddly bits - a parser, a math routine, an edge case. AGENTS.md's "Add many unit tests, but only for non-trivial logic" is the guide for what's actually worth covering.

## See also

- [src/apps/tests/README.md](src/apps/tests/README.md) - the mechanics: adding tests, running the suite, the `--preview` flag, reference naming, the `failing/` folder.
- AGENTS.md `### Testing` - the testing rules (debug not release, treat failures as judgment calls, ISF refs are reference-matched, ...).
- `post-mortems/29-Snapshot Test Infrastructure.md` and `post-mortems/80-Runtime Graph Snapshot Tests.md` - the design of the runner and the IrGraph extension.
