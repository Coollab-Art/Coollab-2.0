# Nodes Menu

*2026 November 22*

Step 5 of the nodes menu plan rewrote the menu: a search over every placeable entry, main tabs on the left, Images by secondary tab, group boxes packed as a masonry, the Inputs & Outputs grid, and a scene's categories and keywords edited in the Inspector. The entries, their spots and what fits a dropped wire came from steps 3 and 4 (`289-Entry Spots.md`, `290-Main Pins.md`).

## Alternatives considered

**A search greys out what doesn't fit, vs hiding it.** Browsing the tabs hides what doesn't fit the wire the menu was opened for, and empty tabs with it. A search never does: what can't be placed in the scene or doesn't plug into the wire is listed after the rest, greyed out, with why on hover, and Enter and the arrows skip it. Hidden, "not compatible here" reads as "doesn't exist", and the user goes looking for a node that is right there.

**The entries worked out once per change, vs every frame.** `placeable::entries`, each entry's `fit` and its search keys are kept in egui's memory, keyed by the document's and the library's revisions, the scene and what the menu was opened for (`widgets::cached`). Rebuilding them per frame walks the library and asks `plug_into` per entry while the user only moves the mouse.

**A scene's categories and keywords as Loro sets and its description as a Loro text, vs one value.** Written whole, two people adding a keyword at once would keep only one of them. As a map of `value -> true` per set, each edit writes only what it adds or removes, and the text merges where each typed. Undo keeps a teammate's set changes; their edits to the description are undone with the user's, as a deleted UiNode's changes are.

**A metadata edit refreshes only the spots, vs the whole document.** The first version routed a metadata change through `Touched::scenes`, which projects the whole document again for every keyword added. Metadata decides where the menus list a scene and nothing it compiles to, so it now has its own `Touched::metadata`: the scene's metadata is read again, and its spots worked out again.

**Group boxes as a masonry, vs a grid of rows.** Every box is as wide; each goes in the shortest column, in order. A collapsed box shows one row and the top half of the next, faded, so more is visibly there; expanding it moves only the boxes after it, never those above, where a grid of rows would push every row below.

**The remembered tabs for the session, vs saved in the user's settings.** The main tab per kind of scene (Particles in a particle scene) and the secondary tab per main tab live in egui's memory. Saving them would bring back across launches a tab the user picked once for one task.

**A scene's properties in the Inspector with nothing selected, vs a dialog.** The Inspector already shows what is selected; with nothing selected it shows the scene being edited - its name, categories and keywords - so there is no extra window to find.~~ A keyword that is a word of the name is flagged there, as the library's are checked (`EntryMetadata::keywords_in_name`).~~ Neither is checked any more: a keyword repeating the name is harmless, and flagging it was more nagging than help.

**A dragged UiNode splices by the main pins that take the wire, vs its first main pins.** The step first had egui-noodle ask the application a yes or no (`may_splice`) for the first main input and output, which refused a transition whose To took the wire but whose From didn't. `NodeContent::pins_onto_wire(id, node, wire)` returns the pins to splice by, or none; the editor walks the main inputs and outputs in order and returns the first pair `Document::verify_move_into_wire` accepts, the same check `graph.move_node_into_wire` makes. The two halves are independent, so the first input taking the wire and the first output feeding it are looked for apart, and the canvas asks once per wire entered, not per frame of the drag. `chain_pins` stays for what a delete closes a chain over, where there is no wire to ask about; the editor drops a bridge that wouldn't plug rather than wiring it refused.

**The search benchmark types into the field it names, vs raw events.** The scenario pushed `Event::Text` into egui's input with no widget focused, which egui drops silently, so it timed frames with no search at all. `TestEditor::type_into` finds the field by its placeholder, focuses it and fails unless it then holds the text; the frames measured send raw input to the field already focused, so the harness's AccessKit lookup isn't timed.

**Where an entry sits in its tab as one enum, vs a group box doing every tab's job.** The Inputs & Outputs tab has no boxes: it is a grid, a row per what the UiNode is, a column per the type of its pin. Its rows first rode on `GroupBox` (Inputs, Outputs, Values, then Inherited inputs), its column worked out again by the editor, and the user called it a hack. `EntrySpot::place` is a `SpotPlace` instead - `Flat`, `GroupBox(..)` or a `Cell { row, column }` the spots code computes once - so each tab reads the shape its layout has, and a search's path names the cell ("Inputs & Outputs > Inputs > Number").
