# Values and the Scene Output

*2026 November 20*

Building a scene needed values the user can set inside it and a preview of what it outputs. A Value UiNode now holds a local value that stays live, an Input UiNode a value the placing graph sets, and Time, Date and Render Size Inputs read the inherited inputs; the preview shows the scene's Output instead of the last UiNode selected.

## Alternatives considered

**A Value is live, vs a constant the compiler folds.** A folded constant is the cheapest to run, but every edit of it recompiles and nothing outside the graph could ever drive it. A Value is read through ~~a blackboard variable (`ValueDeclaration::variable`)~~ an entry of the simulation's value store (`own_ui_node_value_key`, step 7 of the slots plan), the way an unwired pin's value already is, so MIDI or OSC can drive it once steps 7 and 8 exist. Folding stays a separate concept: only a slot declared `compile_time` may be folded, and a "bake this value" option may come later. Its menu name is its type ("Number"), not "Constant".

~~**A Value's hash leaves its value out, vs hashing the whole declaration.** `Hash for ValueDeclaration` reads only its label and type, so editing the value moves neither the compile key nor the source hash of a graph scene holding it: the edit reaches the blackboard and nothing recompiles. An Input's default still recompiles its parents, since it is part of the interface they build their pins from (open in step 7).~~ *(Since step 7 of the slots plan, a Value's value and an Input's default are in no UiNode's kind but in its `pin_values`, set on its input no wire feeds (`Wiring::InspectorOnly`), so the derived hash covers nothing that moves when they are edited; placing a graph scene copies its Inputs' defaults onto the placing UiNode, so a default's edit recompiles no parent either.)*

**Inherited Inputs a kind of their own, vs Inputs flagged with a role.** Time, Date and Render Size Input are `UiNodeKind::InheritedInput { role }`: they declare no slot the placing graph sets, they read `graph.role_parameter(role)`, which the parent's forwarding or the root's driver fills. A placing graph draws a child's inherited inputs as dimmed pins on Auto, forwarded unless wired (section D).

**The preview shows the scene's Output, vs following the selection.** `173-Editor Graph Preview.md` made the preview compile the chain upstream of the selected UiNode, a preview root standing in for an output a graph did not have. With Output UiNodes, the preview shows the first Output in the interface's order (by label), or the one picked in the Preview tab; inspecting an intermediate result is an explicit command (`preview.show_node`), cleared by `preview.show_output`, so selecting a UiNode to edit it in the Inspector no longer changes what renders.

**No Output, or an unwired one, gives an empty preview and a hint, vs a fallback or an error.** Falling back to the last image of the chain would show something, but silently, and a scene placed elsewhere would still have no output; an error on every freshly placed Output would be noise. Both cases show a hint and compile nothing. The user's better idea for later, kept in the vault: the last image drawn as a phantom link to an Output created automatically.
