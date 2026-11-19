A semantic, or role, per pin: what a pin means beyond its data type ([[Time]], [[Render Size]], a transition's progress, an effect's primary image), from which a node's role is derived rather than stored. Designed in the Slots plan and built step by step (post-mortems 247 to 255); this note gathers what is still open. The densest earlier material is the "New runtime data model, pin semantic etc" section of `Roadmap Dev.md` and the pin semantic item of [[Editor]].

## What exists instead today

- A scene declares a `slots::Interface` whose slots carry roles; the ISF importer turns `inputImage` and the `startImage`/`endImage`/`progress` trio into archetype roles, and the editor and the test harness read the roles (`248-Scenes Declare Slots.md`). The render size and the date are role parameters, forwarded by explicit wiring and given by the driver at the root (`249-Role Parameters.md`), and so are the time, the frame delta, the frame index, the frame rate and the time jump, answered by the driver's clock (`250-Clock Roles.md`). Every container forwards the roles its bodies read. A call can step its callee at a fixed rate, and each call counts its own steps (`251-Fixed-Rate Calls.md`).

## What waits for it

- Its taxonomy: the semantic set, how it meets data types, the editor auto-wiring and validating by it; ambient (auto-filled) pins against role pins, and whether semantics live on the `DataGraph` only or the `IrGraph` too ([[Editor]]).
- A scene's interface - computed, never stored - and scene kinds beyond graphs: layers, timelines, switcher cards that are graph scenes ([[Scene]], `211-Scenes and Library Copies.md`).
- The [[Image Switcher (Launchpad Node)]] back in the editor and the library (`224-Scenes as Called Functions.md`): its selection and its per-scene clocks become arguments of its calls, which removes the state it keeps of its own (`HACK(Switcher)`, `222-Flat Module.md`). Its "+" menu ([[Editor]]), whether `DtnSwitcher` splits into a data-level node and an atomic ([[Compiler]]), and the scene calls it puts in gated bodies (`231-Callees Compiled by the Compiler.md`) come with it. It is the first node needing structural state authored, which should not become a second `AuthoredNode` variant ([[Node Identity]]).
- Whether a render takes the variables its step ran with, or none (`223-Step and Render.md`, [[Runtime]]); Date, [[Frame Index]] and [[Render Size]] as source nodes, or not nodes at all ([[Editor]]).
- What a `Source` is, and the key system finished without special cases: a state read as a `State` source, audio as a `Stepped` one, the switcher's state gone ([[Runtime]]).
- A node's update rate set in the editor: the node's inspector and a document field, which `UiNode::update_rate` waits for (`TODO(Time)` in `apps/editor/src/document/translation.rs`); a badge ("1 Hz") on a node whose scene steps slower than the preview.
- Retime: a node turning a clock into a clock, accumulating `frame_delta x speed`.
- A Bundle pin drawn as one pin (`255-Bundles Erased at Codegen.md`): split it into its members and recompose it from a right-click, as Unreal does with a struct pin, so a member can be wired alone without a member node.
- Interpolation helpers: a node lerping a scene's last two states by `tick_progress`; reading the role is enough to build it by hand meanwhile.
- The live tick cap's default (4 per frame, `UpdateRate::fixed_at`) is a guess until measured.

## What the runtime guarantees it (`243-Planned Calls.md`)

- A call's state survives frames nothing pulls it: nothing prunes the states, the op memory or the switchers' states; only the memory of a call no step pulled goes, a cache. Histories are indexed by each call's own steps, so a hidden scene's past waits for it: a depth-2 read on its return sees `[last, previous]`.
- A role parameter is keyed by its resolved value, and a callee that does not read an argument does not move its caller: a still image stays cached while time runs.
- A call stepped at a fixed rate runs its ticks while it is decided, each a pull of its callee's step half (`251-Fixed-Rate Calls.md`).
- A query is an ordinary call feeding a plan input, computed before what depends on it, cached by what it reads, and published.
- `Operand::Stored(key)` should be keyed by its value's hash, as a variable is today, not by a version local to one simulation's value store: the preview and an export would otherwise hold one key for two values, or lose the sharing between simulations.

## Decided, not built: `Value` reshaped to the slot types

The slot type vocabulary is in the `slots` crate (`247-Slot Types.md`), and the `Value` variants already carry the kinds' names (`248-Scenes Declare Slots.md`). What a value stores beyond its kind - its width, unit and colour space - waits for the compiler's conversion ops, until which every value stays 64-bit with a canonical unit:
- One variant per type (`Number`, `Normalized`, `Angle`, `SdrColor`, `Color`...), generated from the same list as `TypeKind` and `Encoding`, so a value knows its type: a constant's output type becomes exact, the editor picks a widget from the value alone, and a Match node narrowing a supertype reads it.
	- => NO, one variant per representation (`Float { value, unit }` shared by `Number`, `Angle`, `Length`): a value could not say its type, and a unit could mismatch it.
	- => NO, a `{ kind, payload, encoding }` struct: it needs a runtime check that its parts agree.
- Each variant holds its type's own encoding: its unit (`Angle { value, unit: AngleUnit }`, none for a `Number`), a colour space, and its width, from the type's whole set - an `SdrColor` in `U8` as well as `F32`, an `F16` through the `half` crate. The data carries its actual encoding: a pixel sampled from an 8-bit image is a `u8` colour, a chain in `f32` gives the same result on the CPU and the GPU, an 8-bit sample goes to an 8-bit DMX output unconverted. A node sees only the widths it accepts; the compiler inserts the conversions.
	- => NO, every value in 64 bits: the tag would lie about the width, and CPU and GPU results drift.
	- => NO, only 32 and 64-bit widths on the CPU: an exception to the rule, and a round trip through `f32` for 8-bit data.
- Absence is `Option<Value>` (`Data::Option` at runtime); `Value::WithAlpha { value, alpha }` and `Value::Infinite` hold the other wrappers. An image or a buffer carries its exact type in a field its producer sets (a PNG decoder says `SdrColor`): a float texture can hold an SDR image, so the format can't tell.
- `SlotType::accepts(&Value)`, through which every write into the value store goes.
- `InputSlot` exists (a contract, a label, a description and its editing information, still a `ValueMetadata`); a compiler pin carries its role alone (`249-Role Parameters.md`); still to come: its `slow_to_change`, the rest of a contract on compiler pins once something reads it, and an `EditingSpec` with one variant per type (an angle's display unit, an enum's option labels, a text's multiline...), evolved from today's per-type `ValueMetadata` rather than added beside it.
- A `Domain` is written in its slot's own type, its bounds being values of that type: an `Integer`'s are integers (inclusive only; an `f64` can't hold every `i64`), an `Angle`'s carry their unit, a `Duration`'s are durations. The same holds for the editing spec's default, soft range and step. By the type, not the encoding: an input accepts several encodings, and its domain can't depend on which arrives. Today's `f64` bounds stand in until `Value` can hold them.
