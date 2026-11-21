# State Seeds

*2026 November 21*

A state's initial value was a callee called with no argument on every miss of its read. A particle system's attributes are states whose first value comes from a Table (the population's columns), so a new Table version must start the state over, and the kernel computing that first value must run only then. A state's initial value became its **seed**: a callee taking arguments, the state's read and write wired from one `StateSpec` (`StateSpec::with_seed_arguments`), and the state seeded again whenever the arguments' key changes.

## Alternatives considered

**Each history entry stamped with the seed arguments' key, vs one "seeded with" key stored on the history and cleared by the read.** Clearing the history when the arguments change is a state change, and a read changes no state while it plans, nor does a render (`223-Step and Render.md`, `243-Planned Calls.md`). So the write stamps its entry with the key of the arguments it was written under (they are inputs of the write, so changed arguments make it run even when its value did not change), and a read sees only the entries written since the last one stamped differently, calling the seed otherwise. Nothing is cleared: entries of an older seeding are invisible and age out by depth. An A -> B -> A change of the arguments still seeds again, since B's entry hides the older A entries. The seed's output is cached by key like any call's, so the seed kernel runs only when its arguments change.

**The seed a callee, vs a plain input pin.** An input pin would be computed every frame; a call is how the pull runs work lazily - the read plans its seed call only on a miss.

**One concept, not two.** Every existing state's initial value became a seed with no argument, seeded once: there is no separate "initial value" next to the seed.

**A read 0 steps ago allowed in the output half only.** The output half shows what the step just wrote (a particle system's output Table is the state as the last substep left it). In the step half a 0-read would read what the step is about to write, so it stays refused, with a warning. The read knows its half from the step-half analysis the function already makes (`FunctionHalf`), not from whether the pull is a render.

**One seed kernel per attribute, vs one seed producing every attribute.** A particle system's read-write attributes are one buffer state each, and a `StateSpec` holds one static type, so a state of a Bundle of every attribute was not an option without a dynamically typed state. Each attribute's seed runs a seeding kernel storing that attribute only, the shader compiler dropping the work it doesn't feed; every state takes the same seed arguments (the row count, the population's role columns, the Init rules' inputs), so they seed again together. An attribute written only at birth is no state at all: the population's column when it gives the value as it is, else its seed kernel's output, a pure op cached by key - a state written back with the same value each step would see its write skipped as unchanged.

## Open

- The stamp is the arguments' cache key, which hashes an op's operand indices and label: a recompile that only moves or renames what feeds a seed seeds the state again, undoing `229-State Across Recompiles.md` for seeded states. The planner proposed keys that say what was computed rather than where it sits; the decision is the user's.
