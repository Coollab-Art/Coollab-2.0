# Convert Redesign

*2026 July 10*

This session redesigned how value conversions work in the IR, around one rule: **a generic convert node for canonical casts; a dedicated node for any conversion that carries a policy** (a knob someone could turn - a unit, a colorspace, a sentinel). And one hard constraint: **no implicit conversions in the irgraph** - every conversion is an explicit graph node (a helper may auto-insert a *generic* one where the target type comes from reflection, but a policy conversion is always the frontend's explicit choice). Concretely: the dead two-param `IrnConvert<From, To>` became a single live builder `IrnConvertTo<To>`; the UBO node lost its conversion logic and became a pure type-checked sink; `IrnTime` was split into a plain `Time` variable read plus a dedicated, config-carrying `IrnConvertTimeToFloat`; and `IrnGraph::add_convert` was deleted. Landed byte-identical (snapshot suite 195/0). Supersedes the conversion parts of `118-UBO Field Type Checking.md`.

## What prompted it

A naming question ("what does `PinKind<Stored = ()>` mean on `IrnConvert`?") unraveled into three findings: (1) `IrnConvert<From, To>` had **zero construction sites** - the only live path was `add_convert`, which built the erased `IrNode::Convert` by hand and never used the typed builder; (2) the `(Time, Float)` arm of `convert_value` had **no live caller** - `IrnTime` already output `Float`, with the seconds cast buried in the runtime's `Source::TimeField` resolution; (3) `connect_field` made the UBO node insert converts, coupling it to logical types.

## The design

**One always-static builder, reified for the dynamic case.** `IrnConvertTo<To: WithDataType>` is the whole generic-convert surface: its input pin is erased (`InputPin<TypedAtConstruction>` - any producer plugs in, static or runtime-typed), its output is a compile-checked `NodeRef<To>`. When the target type is only known at runtime (a reflected UBO field), the frontend's `convert_to(graph, producer, to)` reifies the `DataType` into the right `IrnConvertTo::<dtype::X>` via a `for_each_value_variant!`-generated match. No `From` parameter: a convert accepts any input type - whether a `from -> to` pair is supported is inherently a lower-time `is_convertible` check - so `From` bought zero compile-time safety (and was why the old builder needed the `PinKind<Stored = ()>` bound that started this whole thing).

**The UBO only type-checks.** `connect_field` (find pin by name, insert convert on mismatch) is gone. `IrnUniformBuffer` is wired like any other node: `ubo.input_pin(NAME)?.connect(producer)`. The by-name lookup moved from an `IrNode`-only inherent method to a provided `IrNodeView::input_pin` every node gets, returning `Result<PinConnector>` - the "no pin named X" error fires once at lookup, so `PinConnector` always holds a valid pin and gained an infallible `data_type()`. The convert-then-connect logic lives in the frontend's `connect_uniforms` (compiler-frontend `uniforms.rs`), next to the reification helper - the frontend owns logical->representation conversion.

**Time.** `IrnTime` (which baked "as float seconds" into a source) is gone; the graph now reads the `Time` variable as a logical `Value::Time` (`IrnVariable::<dtype::Time>` -> plain `Source::Variable`) and converts explicitly through `IrnConvertTimeToFloat { component, unit }` - the first real policy-carrying conversion node (`TimeUnit::Seconds`/`Milliseconds`). `Source::TimeField` and its runtime special-case are deleted. `TimeComponent::FrameRate` (1/delta, a derived rate - not a re-expression of the value) is **parked** as a stopgap component with a `TODO(Time)`: a focused Time pass should give it its own derived-value node; blocking this redesign on that wasn't worth it.

## Alternatives considered

**Dedicated nodes for every conversion (`IrnConvertVec2ToIVec2`, ...).** Rejected: the conversion logic already funnels into one `convert_value` table, so per-pair nodes buy nothing at lowering/runtime - they'd be ~8 structs + 8 enum variants of pure boilerplate, growing with every pair. The per-pair shape is right only when a conversion has *config*, which is exactly the rule adopted. The line is "needs a policy", **not** "is lossy": `Int -> Float` is lossy past 2^24 yet has one defensible answer, while `Time -> Float` is a clean division yet needs a unit.

**A `To = TypedAtConstruction` variant of the builder (node carrying `to: DataType`).** Would serve the dynamic case without a reification match, but needs a second `IntoIrNode` impl disjoint from `impl<To: WithDataType>` only if the compiler proves `TypedAtConstruction: !WithDataType` - the exact negative-reasoning trap documented in `119-Unified Pin Connect.md`. The always-static builder has a single impl, so there is no coherence question at all; the match is written once and macro-generated.

**Keeping `add_convert` (or an `add_convert_to::<To>`) on `IrnGraph`.** Rejected on principle: nodes are constructed manually and added via `add_node` like everything else; `add_xxx` sugar that only wraps construction hides the node type and bypassed the typed builder entirely (it built `IrNode::Convert` by hand - which is how `IrnConvert<From, To>` rotted into dead code unnoticed).

**Keeping conversion in the UBO's `connect_field`.** It was convenient (one call did lookup + check + convert + connect) but made the UBO node aware of logical types and of the convert-node mechanism - a sink node mutating the graph around itself. Splitting it also dissolved the bespoke API: `input_pin` + `PinConnector::data_type` are generic node facilities, and the UBO now has *no* wiring API of its own.

**Implicit coercions (auto-insert on `connect` type mismatch).** Deliberately ruled out, permanently: in a node-based tool the graph must show exactly what happens; a silently-inserted conversion cuts against that. This is why "same value re-encoded vs. semantic reinterpretation" (the `Bool -> Uint` unease) carries no mechanical weight here - it only matters in systems that coerce implicitly.

## Deferred

`Color -> Vec4` (colorspace), `Date -> Vec4` (components), and `Enum -> Int` (the `87435468` off-list sentinel wants a representation rethink, not a config knob) stay in the generic `convert_value` table with `TODO(Convert)` markers until a real config need lands. The focused Time pass (`TODO(Time)`: framerate as its own node, the wider Timer/variable design in the vault's Time note) is future work.
