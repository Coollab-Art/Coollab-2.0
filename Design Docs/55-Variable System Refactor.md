# Variable System Refactor

*2026-04-01*

## Context

The variable system needed reworking for several reasons:
- The compiler had an ugly callback (`set_variable: impl Fn(String, Variable)`) in `compile_isf` to register variables during compilation
- The Runtime owned the Blackboard, making it hard for the UI to react to changes (Signals) and for project save/undo-redo
- `create_global_coollab_variables` code was duplicated between editor and test app
- Internal variables used string-keyed HashMaps for a fixed set of 2 values
- Variable data used trait objects with ~60 lines of boilerplate for Clone/Any

## Decisions

### Enum over trait objects for VariableData/VariableMetadata

**Alternatives considered:**
- **Trait objects** (`Box<dyn VariableData>`) with `typetag` for serialization — the previous approach
- **Enum** — the chosen approach

Trait objects required `typetag` dependency, `VariableDataClone`/`VariableDataAny` helper traits with blanket impls, and `Clone for Box<dyn ...>` — ~60 lines of boilerplate. Adding a new variable type was easy (new file, impl trait), but the UI had an `if let` chain that silently ignored unknown types with no compiler warning.

Enum eliminates all that boilerplate, drops the `typetag` dependency, and gives exhaustive match checking. The tradeoff is that adding a new variant requires updating every match site, but the compiler catches all of them.

### One file per variable type

Each type (Float, Bool, Enum, etc.) lives in its own `var_*.rs` file with its Data and Metadata structs. The enums, `Variable` struct, and `hash_data()` live in `variable.rs`. Methods specific to a consumer package (`glsl_type`, `ubo_type_override`, `write_ubo_bytes`, `as_f64`) are free functions at their call sites (compiler or runtime), not methods on the enum.

### VariableId / VariableIdRef (Path/PathBuf pattern)

`VariableId` (owned, like `PathBuf`) and `VariableIdRef` (borrowed, like `Path`). `VariableId` derefs to `VariableIdRef`, so `&VariableId` auto-coerces. `VariableIdRef::new("...")` creates a zero-cost borrowed reference from a string literal.

This avoids allocating a String for every hardcoded lookup like `/Exposed/time`.

### Blackboard owned by the app, not the Runtime

The Runtime takes `&dyn VariableStore` / `&mut dyn VariableStore` as parameters. The editor stores the Blackboard as a separate `BLACKBOARD: OnceLock<Arc<Mutex<Blackboard>>>` static. The test app creates a local Blackboard per test case.

This enables future UI reactivity (wrap in Signals), project save, and undo/redo without the Runtime needing to know about any of that.

### Variables in RuntimeGraphDesc, not via callback

The compiler adds variables (including system variables like `/Exposed/time` (? Not sure if this is a good idea)) to `RuntimeGraphDesc.variables`. The caller registers them on the Blackboard after compilation. No more callback, no more RefCell workaround.

### Hash-based cache invalidation, no version tracking

Removed `version: u64` from Variable and `bump_version()` from Blackboard. The Runtime hashes variable data bytes via `hash_data()` on `VariableData`. For small types (4-16 bytes) this is trivially cheap. And removes the need to remember to update the version, both in the UI and the runtime.

### InternalVariable enum instead of string-keyed HashMap

`InternalVariableId::DeltaTime` and `InternalVariableId::FrameIndex` — a proper enum in `runtime_desc`. `InternalVariables` has named fields and a `get(InternalVariableId)` method with exhaustive match. No more string lookups.

### VariableStore trait

Minimal: `get(&VariableIdRef)`, `get_mut(&VariableIdRef)`, `register(VariableId, Variable)`. `register()` has a `debug_assert!` against duplicate registration.

### EnumData owns its possible values

`possible_values` (renamed `values`, private with getter) moved from `EnumMetadata` to `EnumData`. This makes `EnumData` self-contained — it can compute `as_int()` and `as_str()` without needing metadata. Removed the cached `as_int` field that had a sync obligation. `index` is private with `set_index()` setter.

### EventData encapsulates its two-step firing

`triggered` and `pending` are both private. `trigger_on_next_frame()` sets pending, `on_frame_begin()` transfers pending to triggered. `triggered()` getter for reading. Hashing only depends on `triggered`, not `pending`.

### Should the Runtime have mutable access to variables?

Currently the Runtime takes `&mut dyn VariableStore` because it updates Time, Date, and Event variables each frame. But ideally variable mutation would be handled by a separate system — a dedicated layer that receives MIDI/OSC/HTTP, auto-increments Time/Date, and updates the Blackboard. The Runtime would only need `&dyn VariableStore` (read-only).

However, scripting graphs (Lua/Python nodes) will need to set variables too, and those run inside the Runtime. So the Runtime likely does need mutable access. The current `&mut dyn VariableStore` trait interface is the right abstraction — it keeps the Runtime agnostic of the concrete storage while allowing mutation.

Long-term, Time/Date auto-update could move out of the Runtime into the app layer (or a "VariableManager" that wraps the Blackboard and handles auto-updates, MIDI, OSC, etc.). The Runtime would then only mutate variables when executing scripting nodes.

## Future work

- Time variable should be of type Time (with auto-incrementing, delta time tracking, pause)
- Date variable should be a proper type too
- Variable IDs for ISF INPUTS should use LABEL instead of NAME for nicer OSC names
- Handle duplicate variable IDs properly (silently rename with unique suffix)
- Clear variables when switching shader? (currently system vars are preserved, ISF vars are re-registered)
