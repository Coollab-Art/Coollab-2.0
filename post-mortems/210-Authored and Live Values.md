# Authored and Live Values

*2026 October 25*

*Status: decided, not yet implemented. First step of the serialization plan in the vault's `Serialization.md`.*

Where the values a user sets on a node's unwired pins live, so that they save, undo and sync. Today they exist only in the Blackboard, rebuilt on every compile and carried over by `restore_values_from`, and the switcher's `active_index` is copied into its variable every frame by `push_authored_values_into_variables`.

## Alternatives considered

**Authored values in the document, the Blackboard a projection, vs. `SetPinValue` writing both the document and the Blackboard.** Writing both was the first proposal. It creates two write paths that drift apart: remote changes and Loro's undo change the document without going through `Edit::apply`, and a pin value change deliberately triggers no recompile, so the Blackboard would keep a stale value. Chosen: `GraphNode` holds `pin_values` (non-default values only), `SetPinValue` writes only the document, and the live Blackboard is filled from the document after a compile and then follows the document's change events, local, remote and undo alike. Values are keyed by `(NodeId, InputId)` instead of the label-derived variable id, which ends "two nodes swapping labels swap values".

**Performed values in their own layer, vs. in the Blackboard.** MIDI, OSC and a scene switch in Perform Mode are performed, never saved (`Variable.md`'s authored vs performed). Kept only in the Blackboard, they would be wiped by the next reseed from the document mid-show, so they live in a layer above it that survives recompiles.

**A scene switch is authored while editing and performed in Perform Mode.** `Variable.md` left open whether clicking a scene card belongs in the undo history. It does while authoring, like any value; a performer switching scenes live does not want their history filled with it, and that is Perform Mode's case. The switcher's `active_index` becomes the authored value of its `active_scene` pin, and the per-frame copy disappears.
