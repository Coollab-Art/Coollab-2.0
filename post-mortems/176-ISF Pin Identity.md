# ISF Pin Identity

*2026 September 18*

*Status: implemented.*

A wire has to remember which input of a node it plugs into. With `egui-snarl` that was the input's *position* in the node's pin list, and `to_ui_graph` mapped the position back to the ISF input's `NAME` through `connectable_inputs`. `egui-noodle` leaves pin identity to the application (`InputId`/`OutputId` are opaque `u64`s it stores and compares), so the question had to be answered explicitly.

## Alternatives considered

**A hash of the input's `NAME`, vs. its position.** Positional identity has a live bug: `nodes_library.rs` replaces a node's definition whenever its file changes on disk, so ISF definitions change while a graph is open, and adding an input above an existing one silently rewires every wire past it to the wrong input - `to_ui_graph` resolved positions and could not tell. It is now pinned as a regression test (`reordering_a_shaders_inputs_leaves_wires_on_their_input`). The hash is `utils::stable_hash` - FNV-1a, the same convention `VariableId` uses, so it is identical across Rust versions and across a save and a load, which `DefaultHasher` is not. The name hashed is now the input's slot id, its `NAME` normalized (`inputImage` -> `input_image`, `247-Slot Types.md`): the rule is unchanged, only what spells the name.

**A hash of the name, vs. a minted UUID.** Raised because a name is weak to renaming. For an ISF input it cannot help: the file carries no pin id and the pins are re-parsed on every hot-reload, so a minted id would have to be re-matched to the reloaded pins *by name* anyway - indirection without information. Renaming an input inside the shader does break its wires, and there is nothing to do better with, so the honest behaviour is to make it visible rather than guess: `prune_stale_wires` removes a wire into an input its shader no longer declares and logs it. The UUID is right for the *other* kind of pin - the user-renamable Graph Input pins `Node Identity.md` anticipates, which live in our document and can be minted an id at creation - and `InputId` being opaque leaves room for both under one type.

**Pruning stale wires, vs. leaving them.** A wire into a vanished input has no pin to draw to, so leaving it means an invisible wire the user cannot remove. Pruning acts only when the definition *exists* but lacks the input; while a definition is missing altogether - a shader mid-reload, or failing to parse - the wires stay, because deleting the user's wiring over a transient parse error is the worse failure (`wires_survive_a_definition_going_missing`).

**Node identity, for free.** `instance_label` used to embed snarl's recycled node index and was explicitly unstable. `egui-noodle` never recycles a `NodeId`, so the label is stable for as long as the node exists; what survives a save and a load is still the open `Node Identity.md` question.
