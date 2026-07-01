# Compiled Module and Linker

*2026 May 18*

> **Superseded (2026 July 1, `106-Compile Functions Return IrNode.md`).** The `CompiledModule` + `ModuleSignature` layer described below was retired entirely. `isf::compile` returns a blackbox `IrNode`; the linker re-derives Generator/Modifier/Transition on demand from boundary-port names (`inputImage`/`startImage`/`endImage`) instead of a stored signature; `wrap_module_as_subgraph` is gone (a graph is a node - `add_node` + magenta-plug the unwired image pins). This file remains the record of *why* the taxonomy was introduced.

A test-only fix added `image_input_fallback: Option<&Path>` to `compile_isf`. The parameter was `None` at every production call site, which exposed three deeper problems: the compiler conflated "input mechanism" with "fallback when nothing's wired"; the ISF role (Generator/Modifier/Transition) was buried in string conventions (layer chaining only worked because it knew `"inputImage"`); and Scenes faced the same composition question that a small refactor of `compile_isf` wouldn't help with.

We landed on the compiled-module + linker architecture: each ISF (and eventually each Scene, etc) compiles to a self-contained `CompiledModule` carrying a typed `ModuleSignature`. A linker composes them by wrapping each as a ~~`RuntimeNodeDesc::Subgraph`~~ `OperationKind::Subgraph` node and wiring per-pin connections. ~~Magenta-for-unwired-pin moved out of the compiler into a single `finalize_for_runtime` step.~~ (Superseded: `RuntimeGraphDesc`/`RuntimeNodeDesc` were deleted in chunk D - see `85-IrGraph and OpList.md` - and `finalize_for_runtime` no longer exists. Magenta is now wired in at graph-construction time: the linker's `wrap_module_as_subgraph` plugs it into auxiliary subgraph pins, and `pass_nodes` plugs it into transient-buffer reads. See the 2026 June 14 section of `85-IrGraph and OpList.md`.)

## Alternatives considered

**Small refactor only** (uniform InputPin + batch resolve helper, no module abstraction). The session iterated to this version first. Rejected because it didn't solve the role-distinction problem — `inputImage` would still be string-matched at call sites — and didn't help Scenes face the same composition question. User explicitly chose the bigger architecture.

**Full graph-merge / jumbo build** (flatten subgraphs into one big graph with remapped indices). Deferred. The current subgraph-node model is the natural editing-time form; jumbo wins for export-time perf but breaks command-encoder batching across subgraph boundaries and loses module isolation for hot-reload. Worth doing later when there's a concrete export workflow to validate against.

**Unify `RtnSubgraphDesc` with `RtnSwitcherDesc`**. Rejected. Switcher has bespoke semantics (active-subgraph selection variable, Time/FrameIndex reset on scene change, `version=AlwaysChanges`). Unifying would either leak those into the plain subgraph case or grow a unified type with opt-in fields.

**`link_chain` accepting a leading Modifier with pin promotion** (expose the Modifier's primary pin upward on the parent module). Deferred. Layer stacks always start with a Generator, so the restriction costs nothing today. Pin-promotion's concrete shape will become clear when scenes-of-scenes / nested switchers actually need it. The Switcher post-layer case (where the first Modifier consumes the Switcher node's output) is handled by a separate `link_modifier_chain_onto` that takes the parent-graph upstream node explicitly.

**Variables-as-pins generalization** (variables flow through the same pin mechanism as images). Deferred — a full Blackboard refactor, separate concern. Names chosen generically (`InputPin`, not `ImageInputPin`) so the eventual extension is a kind-discriminated `PinKind { Image, Number, Color }`, not a rename.

**Recognize `Transition` signature but defer the composer**. The ISF spec defines transitions (`startImage` + `endImage` + `progress`). `ModuleSignature::Transition` is recognized by the compiler from day one — otherwise multi-primary-image ISFs would be misclassified — but `link_chain` errors on Transition and no `link_transition_onto` exists yet. Waits for the editor's transition-instantiation flow to give the composer a concrete shape to design against.

**`IsfKind` enum vs `Option<usize>` field for the primary pin**. Chose the enum (`ModuleSignature`). User feedback was the deciding factor: *"i think it's still important to have that distinction between 'main function signature' (generator, modifier, transition), and the secondary params"*. The flat `Option<usize>` would have collapsed Modifier and Transition into the same shape.

**`ModuleKind` vs `ModuleSignature` naming**. User picked `signature`: *"in compiler/language parlance, a function signature describes its type — what inputs it takes, what output it produces."* `Kind` was generic and overloaded with Rust type-system meaning.

**Delegate `RtnSubgraph::kind()` to the inner output node's kind**. Tried during code review, reverted. A subgraph contains both CPU and GPU work internally; the output-node's kind alone doesn't capture the encoder transitions the subgraph needs. Kept the hardcoded `NodeKind::Gpu` and added the concern to the existing "CPU/GPU node distinction needs improvement" list in `Obsidian-Vault/Coollab/CPU Nodes.md`.

## Pure Node Inputs is the immediate follow-up

The transient `shared_context_with_input_pins` helper in `ExecutionContext` exists because the runtime's input-pin channel is separate from how other nodes receive inputs. The planned "Pure Node Inputs" refactor (existing note in `Obsidian-Vault/Coollab/Compiler.md`) replaces `RuntimeNode::execute(&mut ctx)` with `execute(inputs: &[&RuntimeData], &mut ctx)`, deleting the helper. Queued as the next PR rather than folded in: keeps each PR reviewable, and lets the linker land on a known-good baseline so any pure-inputs regressions are bisectable.
