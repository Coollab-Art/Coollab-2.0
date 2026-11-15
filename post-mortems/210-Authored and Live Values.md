# Authored and Live Values

*2026 October 25*

*Status: implemented in the editor (2026 October 25) - `GraphNode::pin_values`, `Edit::SetPinValue`, `graph.set_pin_value`, `EditorState::project_authored_values`. The performed-values layer is design-time: it comes with Perform Mode and MIDI.*

Where the values a user sets on a node's unwired pins live, so that they save, undo and sync. They existed only in the Blackboard, rebuilt on every compile and carried over by `restore_values_from`, and the switcher's `active_index` was copied into its variable every frame by `push_authored_values_into_variables`.

## Alternatives considered

**Authored values in the document, the Blackboard a projection, vs. `SetPinValue` writing both the document and the Blackboard.** Writing both was the first proposal. It creates two write paths that drift apart: remote changes and Loro's undo change the document without going through `Edit::apply`, and a pin value change deliberately triggers no recompile, so the Blackboard would keep a stale value. Chosen: `GraphNode` holds `pin_values` (non-default values only), `SetPinValue` writes only the document, and the live Blackboard is filled from the document after a compile and then follows the document's change events, local, remote and undo alike. Values are keyed by `(NodeId, InputId)` instead of the label-derived variable id, which ends "two nodes swapping labels swap values".

**Performed values in their own layer, vs. in the Blackboard.** MIDI, OSC and a scene switch in Perform Mode are performed, never saved (`Variable.md`'s authored vs performed). Kept only in the Blackboard, they would be wiped by the next reseed from the document mid-show, so they live in a layer above it that survives recompiles.

**A scene switch is authored while editing and performed in Perform Mode.** `Variable.md` left open whether clicking a scene card belongs in the undo history. It does while authoring, like any value; a performer switching scenes live does not want their history filled with it, and that is Perform Mode's case. The switcher's `active_index` becomes the authored value of its `active_scene` pin, and the per-frame copy disappears.

**Pin values beside the payload, not inside `AuthoredNode`.** Inside the payload, a value change would be a `SetPayload` rebuilding the node's instance, which a card click already paid for. `GraphNode` holds `pin_values` next to `authored`, so `SetPinValue` rebuilds nothing. `SetPayload` keeps the node's pin values when it replaces the rest: a first version had each command replacing a payload copy them over (`with_authored`), and a command building a fresh `GraphNode` lost the active card - a rule every caller had to remember, enforced once by the edit instead.

~~**The Blackboard re-projected every frame, until the document has change events.**~~ *(Since [242-Projection from Change Events.md](242-Projection%20from%20Change%20Events.md), only when the document's revision moved.)* **The Blackboard re-projected every frame, until the document has change events.** Projecting only on a document revision change was the alternative; the user didn't mind either, since phase 2 replaces both with Loro's events, so the simplest went in. The projection writes every unwired value pin's authored value or its default, which is what makes undo reach the preview. A variable from a compile older than its pin's change of type is skipped until the recompile lands, rather than reported: it is a transient of the compile in flight, not the user's.

**`Value` derives `JsonSchema`, vs. the command declaring its value as "any JSON".** "Any JSON" with the shape in a doc comment went in first, to avoid deriving on all 22 value types - churn, which is no reason. The derive lets an agent read from the MCP schema which variants exist and what each looks like instead of learning it from a deserialize error, and a new value type joins the schema on its own. The glam-backed types state the arrays glam serializes them as (`#[schemars(with = "[f64; 2]")]`), held to it by a test in `values`; `ImageSize`, from `utils`, gets a mirror there.
