# Wires in the Editor

*2026 November 20*

The editor checked no types: any output could be dropped on any input, the error came from the compile, and a wire held nothing but its source. Now a wire is a document entity holding its conversion (`264-Wire Conversions.md`), the canvas asks one predicate while a wire is dragged, a refused wire offers its quick fixes, a badge near the input shows the conversion, and the Inspector edits it.

## Alternatives considered

**The wire a Loro map with a conversion child map, vs a plain value.** A plain value is overwritten whole, so a peer choosing a policy while another rewires the same input would lose one of the two. `wires/<node>/<input>` is a map of its source (`node`, `output`) and a `conversion` child map whose parts (`kind`, `alpha`, `domain`) are keys of their own, absent at their default, so each merges on its own. ~~A wire stored in the old plain form reads as one with no conversion and becomes a map when first edited.~~ *(Since step 7 of the slots plan, no document holds the plain form - none was created before it - so a wire is always read as a map.)*

**Rewiring in place, vs removing then adding the wire.** Connecting into a wired input used to delete the wire and insert a new one; a delete wins over a peer's concurrent edit of the same wire. `Edit::Rewire` changes the source in place, and `Edit::SetWireConversion` deletes only the keys present, for the same reason. Rewiring resets the conversion chosen for the old source.

**One predicate, the placement first, then `plug`, vs `plug` alone.** `Document::compute_plug` resolves the input's type as the compile does: the target's `Interface::placement` with the candidate wired in (`260-Generic Interfaces.md`), which also answers an implicit map (a Table into an input taking one value), refused by `plug` alone; then `slots::plug` between the two pins. The canvas, `graph.connect`'s availability, the badge and the Inspector all read it, so MCP refuses what the canvas refuses.

**A wire refused with quick fixes highlighted like an allowed one (decided with the user).** While dragging, an input is a drop target when the wire plugs or when it is refused with fixes, with the same highlight and no extra icon; dropping on it opens a menu of the fixes. Hiding those targets would hide the way to make the wire work.

**`Connect` with an optional `quick_fix`, vs a separate command (decided with the user).** With `quick_fix`, `graph.connect` places the fix's UiNode between the two pins and wires both sides as one undo entry; without it, on a refused wire, it is unavailable and its error lists the fixes by their argument names, so an MCP client learns them where it fails. The fixes are built-in scenes (`261-Built-In Scenes.md`) declaring which `QuickFix` they bridge.

**The conversion edited in the Inspector, the badge near the input end (decided with the user).** The canvas's "+" insert button owns the wire's midpoint, so the badge sits a fixed distance before the input pin, its click selecting the wire; the policy, the remap range and the composite colour are edited in the Inspector, not in a context menu. The Inspector also builds the first widgets that edit a pin's value, from each input's editing spec, and the scene-picker dropdowns moved there out of the UiNode body.
