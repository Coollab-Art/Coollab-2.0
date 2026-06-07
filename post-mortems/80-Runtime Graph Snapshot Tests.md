# 80-Runtime Graph Snapshot Tests

*2026 May 30*

The snapshot runner used to only accept ISF `.fs` files. This session extended it to accept Rust-defined `RuntimeGraphDesc`s so we can write tests for non-ISF features (the resize node here, eventually video/audio/NDI/MIDI/Lua/Python). Final shape: each test is a Rust function in `src/apps/tests/src/rtgraph_tests/<folder>/<file>.rs`, optionally paired with a sidecar `<file>.json5` of test cases. The runner discovers ISF files and graph specs together and runs both through one per-test-case pipeline.

## Rust builders, not serialized RuntimeGraphDesc

Chose Rust builder functions over JSON-serialized graphs.

- **Serde + `#[serde(default)]` everywhere**: rejected. `RuntimeGraphDesc` is not serializable yet, as it is a bit tricky and requires some more thoughts. Also the serialization format will probably break regularly during the initial development, and updating all the JSONs would be annoying. A Rust compile error is easier to detect and fix whenever the RuntimeGraphDesc API changes.
- **Higher-level JSON DSL** (`{"kind": "video_player", "file": "...", "time": 2.5}` mapping to hand-written Rust builders): rejected. Only covers pre-coded scenarios, doesn't accept arbitrary `RuntimeGraphDesc`, and the JSON layer adds a translation step over the very thing it's wrapping.
- **Rust builders**: chosen. Adding a field to `RuntimeGraphDesc` causes a normal Rust compile error at the builder, same churn experience as the rest of the codebase. The user flagged that serialization will eventually matter (marketplace / scene sharing) — when that lands the test runner can add a `TestInput::SerializedGraph(PathBuf)` variant; nothing in the current design precludes that.

## Single function-like macro for registration

`runtime_graph_tests!(file1, file2, ...)` in each folder's `mod.rs` emits both the `mod` declarations and a `pub fn tests()` aggregator; each spec's `file`/`folder` are derived from `module_path!()` at the call site.

- **Attribute macro `#[runtime_graph_test]`**: rejected for now. Reads cleanest at the call site but requires a separate `proc-macro = true` crate with `syn`/`quote`/`proc-macro2` deps. For ~2 tests today the proc-macro overhead doesn't pay; mechanical migration to attribute syntax is cheap if we hit 10+ tests.
- **Manual `pub fn spec() -> RuntimeGraphTestSpec` per file**: rejected. ~30 chars of boilerplate per file that says nothing new — module_path is the same `RuntimeGraphTestSpec::new(module_path!(), build)` plumbing in every file.
- **Function-like `macro_rules!`**: chosen. Captures `module_path!()` at the call site; `file` is the listed module identifier, `folder` is the parent module path with crate + kind segments dropped. One spec per file; the file's name IS the test identity. Each test file exposes a fixed-signature `pub fn test(case: &TestCase) -> Result<RuntimeGraphDesc>` builder.

## Build function takes `&TestCase`, called per case

Build signature: `fn(&TestCase) -> Result<RuntimeGraphDesc, String>`. The runner calls it once per test case (was: once per test, reused across cases).

- **Single call per test, multiple cases share the graph**: rejected. Each case in a parameterized test (resize variants) needs a different graph topology — placement and filter are construction-time fields on `RtnResizeToRenderSize`, not runtime variables. Sharing the graph would force the variants apart into separate test files.
- ~~**Build per case, builder reads `case.variables`**: chosen. Mirrors how ISF tests work (variables in JSON5 select inputs); a parameterized test becomes one builder + one JSON5 listing the combinations. The cost is that the graph is rebuilt per case — cheap for runtime-graph tests, irrelevant since ISF still compiles only once (separate code path that prebuilds the ISF graph and reuses it across cases).~~ **Superseded by `83-Node Parameters as Variables.md`**: the builder is now `fn()`, built once and reused across cases like ISF. The reason build-once was rejected here — placement/filter being construction-time fields — no longer holds: they're `Source`-bound blackboard variables, so per-case variation is pure override and the topology doesn't change.

## `apply_variable_overrides` skips unknown keys silently

> **Superseded by `83-Node Parameters as Variables.md`**: reverted to strict (errors on an unmatched key, listing the available variables). The permissive mode below was only needed because runtime-graph builders consumed `case.variables` as build-time config; now every override key is a real blackboard variable (`source`/`placement`/`filter` are `Variable::Path`/`Enum`), so an unmatched key is unambiguously a typo and the "two-field TestCase" idea below was avoided by making the build-config keys *be* variables.

Changed from "error if key isn't on the blackboard" to "skip if key isn't on the blackboard".

- **Strict mode**: caught typos in ISF JSON5 (`/Exposed/color2` instead of `/Exposed/color`) at test time. Useful for ISF.
- **Permissive**: required for the new model. Runtime-graph builders consume `case.variables` at build time (e.g. reading `source`/`placement`/`filter` to select the image and behaviour). Those keys never become blackboard variables, so strict mode would reject every parameterized graph test.
- **Two-field TestCase (`variables` + `build_config`)**: considered. Cleaner separation but a JSON5 schema change for ISF too. Not worth the churn for what is effectively typo-detection. Also more confusing for devs to have two different ways of parametrizing a test.
- Chose permissive. Lost ISF typo-detection acceptable: `compile_isf` already validates inputs against the `.fs` file's declared variables; a misspelled variable in JSON5 silently does nothing, which surfaces as a "ref looks wrong" failure rather than an explicit error.

## Procedurally-generated test patterns committed as PNGs

Test pattern strategy: a `cargo run -p test-pattern-generator` binary draws the pattern (border + grid + corner colour blocks + gradient and greyscale strips + frequency burst + circle + up marker + edge labels via embedded RobotoMono) and writes 3 PNGs (horizontal 1280x720, vertical 720x1280, small 64x36) into `test-images/`. PNGs are committed.

- **Hand-designed PNG**: rejected. No code-review surface; the pattern's content lives outside the repo's history.
- **Public-domain pattern (SMPTE bars, Philips PM5544)**: rejected. Less control over what features the pattern exercises; licensing/attribution adds friction.
- **Procedural generation**: chosen. Pattern design is code-reviewable, deterministic across machines, easy to extend (frequency burst, gradient steps, etc. added across the session as the design iterated).
- **Embed in test runner directly** (generate at test time, never commit a PNG): rejected. Would couple the runner to the font dependency and add ~50ms of generation to every CI run for content that doesn't actually change between runs. Also wouldn't work to test the LoadImage which actually needs a file on disk to load.
- ~~The bin is kept as a separate target with `default-run = "tests"` set on the crate so `cargo run -p tests` still picks the runner.~~ Superseded later the same session: the generator moved to its own `apps/test-pattern-generator` crate. A `bin` inside `tests` put the embedded font + `ab_glyph` dep in the test crate (reads as "why is there a font here?"), and welded the generator to the test harness's heavy dep graph (regenerating a PNG recompiled wgpu/runtime). A standalone crate (deps: just `image` + `ab_glyph`) isolates both. It writes to the sibling `apps/tests/test-images/`. The "only make a package for cross-app reuse" guideline (AGENTS.md) was overridden here on the readability + build-isolation grounds, not reuse. Generator is manual-only, never on the CI path.

## Test asset layout: `isf-tests/` + `test-images/`

The runner accepting more than ISF forced a directory rename. `test-files/` (which held an `isf/` subfolder plus loose input images) became `test-isf/`, and the `isf/` wrapper was flattened away - contents are now `test-isf/atomic/`, `test-isf/complex/`, `test-isf/failing/`. *(Update 2026 May 31: `test-isf/` was itself renamed `isf-tests/` so the asset dir shares a `-tests` suffix with the `rtgraph_tests/` module - see the symmetry section below.)*

- **Keep `test-files/isf/`**: rejected. With the runner no longer ISF-only, "test-files" no longer says what the folder holds, and the `isf/` nesting is redundant when the entire folder is ISF. Flattening also fixed a latent bug: the README advertised `--folder complex`, but with the `isf/` prefix that filter matched nothing - `folder_matches` requires the filter to be a leading path-component prefix of the test's relative dir, which was `isf/complex`, so you'd have had to type `--folder isf/complex`.
- ~~**Chosen**: `test-isf/` holds only ISF `.fs` tests (+ sidecar `.json5`). Each future file-based test kind gets its own sibling `test-<kind>/` (Lua, Python, ...), mirroring the `test_isf` / `test_runtime_graph` module split.~~ **Chosen** (names updated 2026 May 31): `isf-tests/` holds only ISF `.fs` tests (+ sidecar `.json5`). Each future file-based test kind gets its own sibling `<kind>-tests/` (Lua, Python, ...). See the symmetry section below for why the suffix moved from prefix `test-` to suffix `-tests`.

Shared input images moved to a sibling `test-images/`.

- **Leave images interleaved with the `.fs` files**: rejected - the same "which files are tests vs fixtures" confusion `29-Snapshot Test Infrastructure.md` rejected for reference images.
- **Chosen**: genuinely shared inputs live in `test-images/` - the bee/flower photo `isf_test_image.png` and the generated `test_pattern_{horizontal,vertical,small}.png`. Single-use ISF imported assets instead co-locate next to their one consumer `.fs` and import by bare filename: `complex/cursor.png` (already there) and `atomic/gradient.tiff` (moved out of the shared folder next to its sole consumer `imported_two_images.fs`). Bare-filename imports also keep coverage of the "IMPORTED path resolves relative to the `.fs` folder" path (`path_to_folder_containing_node.join(PATH).canonicalize()`, so the file must exist).

## Pattern aspect ratios: 16:9, not 4:3

Horizontal pattern is 1280x720, vertical 720x1280, small 64x36 — all 16:9 (or 9:16).

- **4:3 horizontal pattern**: rejected after testing. Default render is 128x96 (4:3); a 4:3 source means Fit/FitX/FitY/Stretch produce IDENTICAL output (no aspect mismatch to resolve), making the placement tests pointless.
- **16:9**: chosen. Forces aspect mismatch against the default render, so each placement mode produces visibly distinct output.
- Small pattern is 64x36 specifically because the generator's `inset + block + 12` strip math underflows below ~48 pixels of minimum dimension. Tried 32x18 first (would give 4x linear upscale, more dramatic filter visibility); the underflow forced 64x36 (2x upscale). A follow-up could harden the generator to handle smaller dimensions if 4x becomes important.

## File-per-test-variant, then consolidated to variable-driven

Resize tests went through two layouts in the same session:

1. **8 placement files + 4 filter files**, each with `_imghorizontal`/`_imgvertical`/`_downscale`/`_upscale` suffix, sharing a `build_resize_to_render_size(image, placement, filter)` helper in `atomic/mod.rs`.
2. **One `resize_to_render_size.rs` + `resize_to_render_size.json5`** with all 12 cases as JSON5 entries, build function reads `case.variables` to pick image/placement/filter.

Decision sequence:

- File-per-variant was initially chosen over an in-file `variant!` macro because it preserved the "one spec per file, name = file name" symmetry and didn't require macro magic. Acceptable trade-off for 8 variants.
- Consolidation chosen later because (a) it matches the ISF model where one shader has multiple test cases via JSON5, (b) it collapses 12 nearly-identical files to 1 + 1 JSON5, (c) adding a new variant becomes one JSON5 line instead of a new file + ref + mod declaration.

## Reference filename scheme: `{test_name}[-{case_id}][-frame{n}].png`

Iterated several times in one session. Final scheme:

- Dash `-` separates segments, underscore `_` stays inside segments (so `resize_to_render_size-imghorizontal_fit` parses unambiguously: the `-` boundary divides test name from case name even though both contain `_`).
- `-{case_id}` segment is the case's `name` field when set, else `case{idx}`. OMITTED entirely when the test has exactly one case AND that case is unnamed - so `load_image.png` instead of `load_image-case0.png` for the dominant single-case-default-frame shape.
- `-frame{n}` segment is OMITTED when the case's `frames` is `[0]` (the implicit default). Multi-frame cases get `-frame0`, `-frame1`, ..., `-frame100`.
- Decision sequence (every step user-driven): `_t0_f0` legacy → `_{case_name}_f{frame}` (added `name`) → drop `_f0` for single-frame → drop `_t0` for single unnamed case → switch separator to `-` → spell out `frame` instead of just `f`.

Result: `load_image.png`, `resize_to_render_size-imghorizontal_fit_x.png`, `weird_worms-frame100.png`, `bool-case0.png` (multi-case unnamed), `time-frame30.png` (single case, multi-frame). The dominant single-case default reads as just the test name, exactly as a user would expect from looking at the test source.

## `-imghorizontal`/`-imgvertical` naming

Source-orientation suffix gained the `img` prefix specifically to avoid collision with `fit_x` (FitX = "fit horizontally").

- `fit_horizontal` initial naming: rejected after the user pointed out the collision. `resize_to_render_size-fit_horizontal` reads as either "Fit a horizontal source" or "Fit horizontally" depending on the reader.
- `imghorizontal`: chosen. `img` glues the prefix to the orientation as one logical unit, making `fit_imghorizontal` parse uniquely as "Fit with a horizontal-image source".

## Filter test name ordering: `downscale_linear`, not `linear_downscale`

Filter tests sort as `filter_downscale_linear`, `filter_downscale_nearest`, `filter_upscale_linear`, `filter_upscale_nearest`. The two downscale tests sit adjacent, the two upscale tests sit adjacent. Trivial concern but consequential for human scanning when 4+ filter tests live next to each other in the CLI output and `refs/` directory.

## `test_isf` + `test_runtime_graph` symmetry

~~The ISF compile path and the runtime-graph builder path live in symmetrically-named modules — `src/apps/tests/src/test_isf.rs` and `src/apps/tests/src/test_runtime_graph/`.~~ *Update 2026 May 31:* the runtime-graph module was renamed `src/apps/tests/src/rtgraph_tests/` and the ISF asset dir `test-isf/` -> `isf-tests/`. The lasting symmetry is now asset-dir `isf-tests/` <-> module `rtgraph_tests/` (shared `-tests` suffix), NOT the two Rust modules to each other - the ISF loader module deliberately stays `test_isf.rs` (it's the compile-path code, not the asset dir). Earlier names were `isf_input.rs` and `graph_tests/`, asymmetric and load-bearing on "input" framing. Renamed because the modules ARE the two kinds of tests, not "inputs" feeding something else.

## Stale-reference detection: recognize refs structurally, not against current cases

`is_reference_for_test(filename, test_name)` decides whether a file in `refs/` belongs to a given test - used both to flag stale refs (Compare mode) and to wipe a test's refs before regenerating (`--update-refs`). The decision was *how* it recognizes ownership.

- **Match against the current test cases** (original approach): build each case's expected id (`name` or `case{idx}`) from the live `TestCase` list and check the filename's `-{case_id}` segment against it. Rejected. It ties recognition to the *current* cases, which is exactly backwards for stale detection: a ref left behind by a removed or renamed case no longer matches any current case, so it's silently NOT flagged as stale - defeating the check's whole purpose.
- **Structural recognition** (chosen): a file belongs to `test_name` iff it's `{test_name}.png` or `{test_name}-<anything>.png`. No consultation of the case list. Renamed/removed cases are still recognized and flagged. Safe against sibling-name collisions because test names are snake_case (no `-`): after stripping the `test_name` prefix, a leading `-` is always our own case/frame separator, never another test whose name shares this prefix (`foo` cannot claim `foo_bar.png`). This also let the per-case `test_cases` parameter drop out of `is_reference_for_test` / `remove_reference_files` entirely.
- Folded into the same change: the legacy `_t<idx>_f<frame>` recognition branch was removed (migration complete, see strikethrough above), and the tmp diff files were renamed `_new`/`_reference` -> `-new`/`-reference`. The dash form isn't cosmetic: it makes the diffs share the test's dash-scheme prefix so `is_reference_for_test` recognizes them too (including the bare single-case stem `{test_name}-new.png`), closing a gap where bare-case tmp diffs were never cleaned up.