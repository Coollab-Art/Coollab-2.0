# Function Slots

*2026 November 20*

*Superseded by [333-Function Inputs and Owned Picks.md](333-Function%20Inputs%20and%20Owned%20Picks.md) - describes the old function slots, now function inputs whose type is a signature, picks hidden UiNodes.*

Filter needs a predicate, and the Switcher a transition: a scene a UiNode calls, chosen by the user. Now an interface declares function slots (`Interface::functions`, `FunctionSlot`), each with a constraint a picked scene must fit (`FunctionConstraint::{OnRow, Archetype}`, one ~~`verify_fit`~~ `fit`), the UiNode stores its picks (`SceneNode.picks`), the compile calls the picked scene (`compiler::BoundSlots`), and the UiNode shows a dropdown of the fitting scenes (`graph.pick_scene`).

## Alternatives considered

**A scene picked in a dropdown, vs functions as values on wires (decided with the user).** A function type in the slot system, and what a wire carrying a function rather than data means in the editor, are a concept of their own the user chose to defer. The slot keeps its shape when wires come: what changes is where its value comes from.

**A list of its own on the interface, vs an input flagged `compile_time`.** The plan called it "the same input type, restricted to a compile-time choice". A function has no pin and no parameter - nothing flows into the callee at runtime - so as an input it would have been an input every reader of inputs skips. `InputSlotContract::compile_time` stays unused.

**The pick is part of what the UiNode authored, so changing it recompiles.** It goes through `Edit::SetAuthored` (now `Edit::SetKind`, `266-Graph Scenes.md`), whose content is already hashed into the compile key, and the scene is compiled once per set of bound types and picks. A picked library entry is copied into the project as placing one is, and a picked scene counts as one the UiNode runs (cleanup, export, updates from the library).

**Fit by the row's members, vs by exact interface.** An `OnRow { table, gives }` predicate may read any subset of the bound table's members, each found by role then id and typed as the column holds, and must output exactly `gives`; a generic candidate, or one with function slots of its own, is refused.
