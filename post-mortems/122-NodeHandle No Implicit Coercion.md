# NodeHandle No Implicit Coercion

*2026 July 11*

*`NodeHandle` was replaced by `NodeOutputs` in [135-Dtn Nodes and Compiler Phases.md](135-Dtn%20Nodes%20and%20Compiler%20Phases.md) - it addressed outputs as node index + slot, which is wrong for a multi-output composite. The no-implicit-coercion guarantee this file establishes is kept: `sole()` / `get(name)` replace `output_pin()` / `output_pin_named(name)`.*

`NodeHandle` (the producer handle for a nested graph / pre-erased `IrNode`, whose output type isn't in the Rust type system) used to coerce implicitly to a producer: it implemented `IntoOutputPin` and `ConnectInto` by reading its **first** output, so `pin.connect(graph.add_node(some_graph))` just worked. This session removed that coercion. `NodeHandle` now stores *all* its outputs and exposes explicit selectors - `output_pin()` (errs unless there's exactly one) and `output_pin_named(name)` - and no longer implements the coercion traits. Supersedes the relevant part of `117-Typed Producers.md`.

## What prompted it

Reviewing the `first_output_data_type` field: a nested `IrnGraph` can expose several named outputs (`add_output`), so the implicit "coerce to first output" silently picked output 0 for a multi-output node, with no way to address the others and no signal that it was ambiguous.

## Alternatives considered

**Remove the implicit coercion (chosen) vs keep it with a runtime guard.** Keeping the ergonomic `connect(handle)` and just `debug_assert`ing single-output was rejected: the coercion traits (`IntoOutputPin`, `ConnectInto`) are infallible by signature, so a multi-output misuse could only panic, and the whole point was to make multi-output *selection* explicit. Removing the impls makes `connect(multi_output_handle)` fail to compile, forcing an explicit `.output_pin()` / `.output_pin_named()`. Caller cost was near-zero - every existing graph/erased-node producer already wrote `.output_pin()` explicitly; the compiler flagged the handful that didn't (`link.rs`, two test sites, and later three `tests`-app sites that used the implicit path).

**Compile-time prevention vs runtime.** True compile-time "multi-output can't coerce" isn't achievable: a graph's output count is a runtime property and `add_node(graph)` is committed to one `NodeHandle` type, so the impls can't vanish per-instance. `NodeRef<T>` stays the single-output, statically-checked, freely-coercing handle; `NodeHandle` is the multi-output-capable one that requires explicit selection. `output_pin()` returning `Result` (errs unless exactly one output) is the enforcement point - a fallible sole-output accessor, mirroring the `Time` op's `let-else` style rather than a `debug_assert`.

## Note

This pairs with the render-pass work (`121-Render Pass Bind Group Indices.md`) only in spirit - both make an implicit positional/first-element assumption explicit. They're independent changes.
