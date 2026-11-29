Research for step 2 of the functions plan ([[ValueFunction]]), 2026-11-29: can `naga_oil`, the `wesl` crate or Slang take over what our naga-IR composer (`compiler/src/wgsl_composer`, `273-WGSL Composer.md`) must learn next? The needs: (a) parts calling other parts' functions, (b) one part specialised per bound argument, deduplicated by hash (monomorphization: WGSL has no function pointers), (c) module imports by identity (library path + content hash, two versions coexisting, unreached items dropped), (d) generic parameters as WGSL aliases and conditional code (`@if`), (e) errors on the author's own lines. Waiting for the user's decision; the conclusions move into a post-mortem once it is built.

## naga_oil => NO

- Archived 2026-10-21 ("the Bevy project has migrated to WESL"), 33 issues frozen. Last release 0.23.0 depends on `naga ^30`, which our fork (30.0.1) satisfies - the fork was never the obstacle 273 said it was. Its lag behind naga releases ran 2 to 77 days.
- It composes through a regex preprocessor over text (`#ifdef`, `#import`, `#{DEF}`), parses each module separately to naga IR against "headers" written back to WGSL, and builds a `naga::Module` from the pieces. Names are mangled `item` + `X_naga_oil_mod_X` + base32(path) + `X`; unused items dropped; modules keyed by arbitrary path strings (so `lib/foo@hash1` and `lib/foo@hash2` could coexist).
- (b) doesn't fit: specialisation only by scalar shader defs (bool, i32, u32), and `override fn` is global to the shader - two consumers can't bind one function differently. (d) doesn't fit: text `#if`, not `@if`; aliases broken across modules (issue #79). Its arena copy (`derive.rs`) uses `..` patterns and a `_` arm, so a naga update adding a field isn't a compile error (ours is), and it panics internally (about 59 `unwrap`/`panic`). Adopting it means owning an unmaintained crate doing in text what we do in IR.

## The wesl crate => NO as the composer; its `import` syntax => yes for authors

- `wesl` 0.6.0 (2026-10-04), breaking every 1-2 months, active (repo moved to `github.com/webgpu-tools/wesl-rs`), MIT OR Apache-2.0. Its own parser (`wgsl-parse`), no naga dependency; its `to_naga` is "unfinished" and unwired. Output: WGSL text and a source map by declaration name, never a naga `Module`, never spans. Runtime use is supported (`Resolver::resolve_source`, `VirtualResolver`, `Router`, `compile_async`); `strip` drops unreached items; manglers selectable (escape, hash, reversible).
- Spec (`github.com/webgpu-tools/wesl-spec`): imports and conditional translation (`@if/@elif/@else`) are drafts, no stable version. Generics in wesl-rs are "super experimental" (a `@type(T, ...)` attribute copying a function per type, outside the spec); proposal 222 "Module Parameters" specifies only const parameters, type and function parameters "Future". No naga plan for WESL imports (closest: gfx-rs/wgpu#6359); naga source maps (#7463) and custom spans (#6383) open with no work.
- Decisive: it reads only WGSL/WESL, while GLSL scene files and modules (ISF, Shadertoy, v1's library) must compose with WGSL ones in one shader - only naga IR is common to both, so composing there is needed anyway, and a second composer for WGSL alone would duplicate it.
- (b) is not given but could be built on top: one generated virtual module per instance (`instances::<hash>`, the author's code plus a generated `fn x(p)` forwarding to the bound argument's instance), wesl then deduplicating by path, mangling and stripping - the same work as copying naga functions with renamed calls, so no gain. (e) doesn't fit (naga's errors point into the composed text, back to a declaration only by name - our per-line mapping, `code_on_its_file_lines`, would be lost); and it is the second WGSL front end 273 rejected.
- Its syntax for authors fits: imports must come first in a file, so `import a::b;` lines can be read by us and removed before naga parses the rest, keeping naga's line numbers. Inline paths (`a::b::c()`) can't: naga doesn't parse them. `@if` can't be removed without a parser, and naga refuses unknown attributes: it needs our naga fork to accept it (a deep problem, the fork exception of `GENERAL.md`) or waits until a reader needs it.
- Type parameters as `alias T = vec3f;` per instance work with naga today, no WESL needed.

## Slang => not now; maybe later for our shipped nodes, ahead of time

- Rust bindings immature: `shader-slang` 0.1.0 (one release, July 2025, dylib only through `SLANG_DIR`/`VULKAN_SDK`, bindgen); `slang-rust` alpha with a vendored CMake build. Release archives 25-84 MB per platform. Loading its core module costs about 100 ms per global session; no published latency for a small module (would need a local benchmark). Apache-2.0 WITH LLVM-exception, Khronos-hosted, releases every two weeks.
- Its WGSL target works (the playground) but is immature - several WGSL emission bugs filed this very week (#14754, #13572, #14187, #14753) - and is validated against Tint, not naga; naga's SPIR-V front end has open control-flow bugs (#4449, #11163). A Slang path would need a test that every node's output passes naga.
- What it would bring: generics checked at definition, `associatedtype`, overloads, modules, link-time types (`extern struct S : IShape;`) - "pass a function to a node" maps onto a struct implementing an interface given as a generic or link-time type, not a raw function value - and autodiff (forward through generics and interfaces, `min`/`max`/`smoothstep` built in, bounded loops), which is what exact SDF normals need.
- What it would not replace: the graph layer (passes, bindings, `shader_interface` reflection, particle kernel planning), the ISF and Shadertoy GLSL importers. Its output is one more naga input; the composer stays either way.
- Browser: `slang-wasm` about 25 MB raw, about 8 MB brotli - acceptable for a browser editor only if worth the download. Errors map to Slang lines; mapping a later naga error back needs its source map plumbed through ours.
- For user nodes recompiled live, its cost (tens of MB native library, a session's 100 ms, two compilers on the error path) outweighs its gains; ahead of time, for our own shipped nodes, only autodiff would justify a second language - revisit when exact gradients become the bottleneck (`gradient_of_<id>`, the 3D renderer's SDF normals), rather than now.

## Recommendation

- Keep composing in naga IR ourselves: (a) and (b) as step 2 planned, (c) in step 3, our import already exhaustive by construction.
- Authors write WESL's top-of-file `import a::b;` (step 3), read by our own reader; `@if` deferred until the dimension generic needs it, then through the fork.
- Type parameters as per-instance aliases, no WESL.
- No Slang now; reopen for autodiff.

## Also from this research

- [[Infinite Field Language]] for the authoring conventions and computed properties of steps 3 and 4.
