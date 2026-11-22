# Main Pins

*2026 November 22*

Step 4 of the nodes menu plan made a wire dropped on empty canvas, or a UiNode inserted into a wire, go through an entry's main pins (`Interface::main_inputs`, `main_outputs`), checked by one rule, `Interface::plug_into`, which the editor's `compute_plug` and the nodes menu's `placeable::fit` both ask.

## Alternatives considered

**The wire check in `slots`, vs kept in the editor's `compute_plug`.** The menu has to ask whether a wire would plug into an entry not placed yet, with no UiNode, no drawn pin and no graph around it; the editor's check started from two placed UiNodes. Lifting its pure part (`placement`, then the bound type, then `plug`) into `Interface::plug_into` leaves the editor only what is its own - wires between scenes, a scene not loaded, the UiNodes and pins resolved, the other inputs' wires - so the drawn wire and the menu's offer can't disagree.

**An archetype's main pins in its own order, vs the image pins.** The editor wired a dropped wire into the first image input (`primary_image_input_of`), so a Number or Table wire found nothing. An archetype says which inputs a wire is meant for - a modifier's, a transition's From then To, a blend's Over then Under - and each is offered: a transition fits an image wire through both, and the command wires the one chosen (`input`), the first by default. With no archetype, every positional input taking a wire is a candidate and the first accepting one is wired; the planned maths entries are to declare archetypes where one fits, so this fallback stays for comparisons and constructors.

**What fits is what plugs, vs a ranking of the fits.** Allowed and rows read both fit, a quick fix does not: ranking a direct fit above a Table read per row would need Tables to be finished first.

**A dangling wire of one pin, vs several.** `DanglingWire` held a list "for a bundle of wires picked up together", which the canvas never made; one pin keeps `fit` a single question, and a gesture picking several wires up would come with its own rules.

**Completing a wire refused when the entry doesn't fit, vs placed unwired.** `AddNodeCompletingWire` placed the UiNode with no wire when it had no image input, and added its wires with no type check. It now asks the same `fit` as the menu, wires the pin chosen (`input`, or the first that fits), and is unavailable, saying why, for an entry that fits nothing: the menu never offers one, and an outside client gets the reason rather than a UiNode it did not expect.
