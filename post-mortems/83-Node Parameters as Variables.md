# Node Parameters as Variables

*2026 June 7*

The `resize_image` snapshot test overloaded `TestCase.variables` to carry two unrelated things: build-time graph config (it read `source`/`placement`/`filter` to pick topology) and runtime blackboard overrides. That forced `apply_variable_overrides` permissive (`80-Runtime Graph Snapshot Tests.md`), which killed ISF typo detection. Rather than paper over it with a second test-only field, this session pursued the product direction: node parameters become controllable by Variables, so the test needs no build-config and drives everything through blackboard overrides. Plan 1 (this work) ships that on today's `RuntimeGraphDesc`; the larger two-graph architecture it points toward (Plan 2) is parked in the vault, not built.

## Decision: `Source<T>` (Constant | Variable) for node parameters

A node parameter is `Source<T> = Constant(T) | Variable(VariableId)` (in `runtime_desc`). `Constant` is the compiler's zero-ceremony default; `Variable` binds the param to the blackboard so OSC/MIDI/script can drive it. `version()` hashes it via `VersionContext::hash_source` (the literal for `Constant`, the variable's current value for `Variable`) - forgetting that breaks cache invalidation.

Alternatives considered:
- **Full "everything is a node" dataflow** - constants, variable reads, and render size all become producer `RuntimeNode`s, every param a typed pin. Rejected *for now*: it needs a typed `NodeOutput` value-union and makes the compiler spawn+wire a node per literal, which only pays off once an optimizer constant-folds it away. That's the Plan 2 two-graph architecture (authoring IR lowered to an optimized register-machine form); `Source<T>` is forward-compatible with it - it *is* the folded form (inlined literals + live exposed-variable reads), so it's a down-payment, not throwaway. Captured in the vault.
- **Bespoke per-param enums** (a fresh `Literal | Variable | RenderSize | ...` enum per parameter type, like the existing `UniformSourceDesc`). Rejected: that duplication is exactly what the user flagged as clunky; one generic `Source<T>` reused everywhere, and `UniformSourceDesc` folds into it in Plan 2.
- **Render size as a system Variable** (so "use render size" = bind to it). Rejected: the Blackboard holds persistent user constants, not per-`render()`-call ambient state. Render size is a parameter of the render call, not a variable - see the `ResizeTarget` decision below.

## Decision: `Path` is its own variable type, owning canonicalization

`Variable::Path(PathData, PathMetadata)`, where `PathData` is a newtype (in `variables`) holding the raw path ~~plus an `OnceLock`-memoized `CanonicalizedPath`. `LoadImage` resolves through `PathData::canonical()`, so the canonicalization is computed once and shared; the node no longer keeps its own canonical-path cache.~~ *(2026 October 31: nothing canonicalizes any more - a relative path is joined to the root the runtime is given, the project's folder (`208-Project Assets.md`), so the cache and `CanonicalizedPath` are gone.)*

Alternatives considered:
- **`String` + `StringKind { FreeText, FilePath }`** (a path is just a string the UI shows a file-picker for - the "type-as-metadata" idea). Shipped first, then abandoned: a path has *behavior* (canonicalize, memoize, invalidate) that a bare string can't justify, so it earns a distinct type. `String` stays as a genuine free-text type (the `kind` was dropped).
- **Cache the canonicalization on the node, or on the variable.** Rejected both: the node would re-canonicalize per consumer, and "on the variable" wouldn't help `Source::Constant` (a hardcoded path needs the cache too). Putting it on a `PathData` newtype is the single home - reused by both `Constant(PathData)` and `Variable::Path`, so every consumer shares one `canonicalize` syscall. (The user's framing: "getting the canonical path from a path is a typical query on a path, so the cache lives in the right place.")

## Decision: render size at the resize node is ambient, not a variable

`RtnResizeImageDesc.target_size: ResizeTarget { Fixed(ImageSize) | RenderSize }`; `RenderSize` reads `ctx.render_size` at execute. This delivers the future flagged in `81-Render Size at the Output Boundary.md` (the test had hardcoded `case.width/height` "pending the variable refactor").

Alternatives considered:
- **A render-size Variable** (Vec2/size). Rejected: render size is an ambient `render()` parameter, not persistent blackboard state (see the `Source<T>` decision). In the eventual node-graph it becomes a RenderSize producer node feeding a pin, not a variable.

## Decision: build-once rtgraph tests + a discovery-time registration guard

The rtgraph builder signature changed from `fn(&TestCase)` to `fn()` - the graph is built once and reused across cases, exactly like the prebuilt ISF path (both kinds now share the build-once-then-vary-by-overrides shape). Per-case variation comes purely from blackboard overrides.

This **supersedes** `80-...`'s "Build function takes `&TestCase`, called per case": that rejected build-once because placement/filter were construction-time fields. They're now `Source`-bound variables, so the topology no longer changes per case - the original objection is gone.

A forgotten test is caught by a **discovery-time check** (`enforce_all_rtgraph_files_registered_or_exit`): every `cargo run -p tests` walks `rtgraph_tests/` and errors if a `.rs` file isn't registered via `runtime_graph_tests!`.

Alternatives considered:
- **`automod`** (filesystem-scanning macro to auto-`mod` the files). Rejected: it only generates the `mod` lines, not the per-module registration, so it'd need `inventory`/`linkme` too - two deps + link-time magic.
- **A `#[test]` guard.** Rejected: it only fires under `cargo test`, but a dev adding a graph test runs `cargo run -p tests --file my_test` and would just get a misleading "no such file". The discovery check fires in that exact flow with a message naming the file and the fix.

## Decision: enum overrides accept index *or* label; strict unmatched-key error restored

`apply_variable_overrides` errors again on a key matching no registered variable (listing the available ones) - restoring the ISF typo detection `80-...` gave up. This **supersedes** `80-...`'s "skips unknown keys silently": every override key is now a real blackboard variable, so an unmatched key is unambiguously a typo.

Enum overrides in json5 accept a JSON number (selects by index) *or* a string (selects by label). Both are kept rather than strings-only:
- **Strings-only** reads best and is robust for our macro-generated unique-label enums. But ISF dropdowns (`long.fs`) have **duplicate labels** (two `"green"` at different values) and out-of-range indices the tests deliberately exercise - neither is addressable by label. So a number selects by index (the unambiguous selector), a string by label; an ambiguous label (shared by >=2 values) errors and points the author to use an index.
