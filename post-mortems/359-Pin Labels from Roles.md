# Pin Labels from Roles

*2026 December 13*

Step 1 of the library plan. A slot's label was its declared label, else its id title-cased, so every Brick's output read "Main" on the canvas, the name of the WGSL function computing it, and an ISF's "Image": code names, meaningless to a user. A label is now its declared one, else the default of the archetype part it plays (`ArchetypePart::default_pin_label`), else its id title-cased; main pins are drawn as arrows, as in Coollab 1. Decided with the user on 2026-12-12.

## Alternatives considered

**A main pin's default label empty, vs hiding the labels of main pins.** Hiding every label of a pin playing an archetype part would also hide a name the user gave: a graph scene's Output UiNode named "Mask" plays its template's output part, and its UiNode placed elsewhere would lose that name. A default is overridden by a declared label, so the rule is one fallback chain for every format: declared, else the role's default, else the id. The default is empty for a scene's one main input or output (`generator.output`, `modifier.input`, `modifier.output`, `sink.input`, `blend.output`, `transition.output`), whose arrow already says what it is.

**Uniform words for the pairs, vs each Brick's own.** Two main pins of one scene must be told apart, so a blend's `over` and `under` read "Over" and "Under" and a transition's `from`, `to` and `progress` read "From", "To" and "Progress", whatever the slot ids - every blend and transition alike, and none has to declare them.

**Two readings of a label, vs one that may be empty.** The canvas prints `pin_label`, none for a scene's one main pin declaring no label; anything naming a slot in words - the Inspector, an error ("the value set on pin \"\" ...") - reads `label`, the part's name in words standing in ("Input", "Output", `ArchetypePart::name_in_words`). The pin label is an `Option` rather than an empty string, and the editor's `Pin` carries both readings: with one `String` that may be empty, the error refusing a wire into a modifier named its input "" until review caught it. Printing "Input" and "Output" on the canvas would bring back the noise "Main" was.

**Main pins drawn as arrows, vs a colour or no mark.** The colour already says the pin's type family, and a pin with no label needs something saying it is the one an effect works on. `egui-noodle`'s `PinShape` exists to give a shape a meaning the application picks; `PinShape::Arrow` points along the flow on inputs and outputs alike, its dots moved towards its wide end.
