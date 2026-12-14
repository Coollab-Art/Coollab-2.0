# Bool Wires

*2026 November 22*

A Bool and a number never plugged into each other: the runtime turned a Bool into a number only as the compiler's own step for a uniform (`KindStep::ShaderStorage`), and a Table's column retyped from a number to a Bool read any number but 0 as true, in code of its own. Step 5b of the nodes menu plan made them plug both ways on a wire, through one rule in `slots` (`bool_as_number`, `number_as_bool`).

## Alternatives considered

**A Bool into a number as a wire reading, vs a subkind.** ~~It reads one way only - 1 for true, 0 for false - which is what a subtype is. But a subkind chains: `Number` is a subkind of `Color`, so a Bool would also reach a colour as a grey, and plug silently into any image's colour input. It is a `WireReading` (`BoolToNumber`) with no choice of its own instead: the wire's badge says "0 or 1", and its Inspector says there is nothing to choose (`WireReading::has_choice`). The shader's storage keeps its own step, as it converts a Bool into a uniform field that no wire feeds.~~ A subkind of `Number`, the user decided: it reads one way only, and reaching a colour as black or white is wanted, not a risk - a Bool driving a colour is a common patch. Into a kind of number it is no subkind of (`Integer`, `Normalized`), it stays ~~a choiceless `WireReading::BoolToNumber`~~ a route through `Number` (`367-Conversion Routes.md`); the shader's storage keeps its own step only for an `Integer` field.

**A number into a Bool true above a threshold the wire owns, vs any number but 0.** "Not 0" makes 0.001 true, and a slider's 0.1 noise flip a switch. True strictly above a threshold, 0.5 by default (`TruthThreshold::DEFAULT`), reads a 0-to-1 value as the user expects, and the wire's Inspector moves it. A signed value (-1 to 1) is true when positive (`TruthThreshold::SIGNED`), its middle. A Table's number column retyped to Bool follows the same default, so a value means the same true or false on a wire and in a cell. An ISF's own bool written as a number keeps the spec's reading, any number but 0.

**Event and Bool, vs left apart.** An Event is a moment and a Bool a state: converting one into the other is its own decision, not asked for here.
