# Every and Flip Flop

*2026 November 26*

The Events tab's first two nodes, so it appears in the nodes menu: Every fires an event at a fixed period, Flip Flop alternates an incoming event between two outputs. Both are built-in scenes (`built_in/events.rs`) composing a state with plain ops; Once, Gate, Do N and Sequence stay to build the same way (`Control Flow Nodes.md`).

## Alternatives considered

**Every and Flip Flop together, vs Flip Flop alone.** The user asked for one node to make the tab appear and suggested Flip Flop. Alone it would sit unusable: almost nothing in the library gives an Event (a particle scene's "finished", little else), so Every comes with it as the source, and the pair makes something visible (a layer blinking).

**Each a composite of a state and existing ops, vs an op of its own.** Every keeps the period count its time was last in (a Number state, seeded at -1 so the first step fires), Flip Flop which output fired last (a Bool state); the rest is math expressions and conversions. A dedicated op per node would hide state the runtime already keeps generically (`StateSpec::read` / `write`), and each later control-flow node would need another. The cost is logic written as arithmetic on 0 and 1 (`abs({was_a} - {fired})`), which a few logic ops would say directly (an open question in the vault).

**An event made by an op (`OpEventWhen`: fires on each step its Bool holds), vs a Bool-to-Event conversion on wires.** Converting between Event and Bool on a wire was left as a decision of its own: an event is a moment, not a state, and whether a Bool held for ten frames fires once or ten times is a policy the user would pick. The op is the compiler's own building block, offered on no wire, so that decision stays open.

**Flip Flop's outputs A, B and Is A (an Event, an Event, a Bool), vs one Bool that flips.** Two events follow Unreal's Flip Flop, which a user coming from it expects, and let each side trigger something; Is A keeps the state readable as a value. ~~Its first output being an Event lists it in the Events tab by the menu's no-archetype rule (a scene's first output), with no archetype invented for control flow.~~ *2026 December 13: every built-in scene plays an archetype since step 11b14; Flip Flop is a modifier of its `event` into A, B and Is A playing no part, so it still reads and wires as an event node, listed in the Events tab by its subject, an event, still with no archetype invented for control flow (`358-Renderer and Analyzer Folded into Modifier.md`).*

**Every counts periods of the inherited time, vs accumulating frame deltas.** Counting `floor(time / period)` against the last step's count needs no running sum that drifts, fires once per new period whatever the frame rate, and fires again after a jump of the time (a loop, a seek), where an accumulator would not notice.
