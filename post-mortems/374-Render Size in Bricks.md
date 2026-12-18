# Render Size in Bricks

*2026 December 17*

A Brick had no way to read the render size or its aspect ratio. Its author had to declare a `Size2D` input and the user had to wire a Render Size Input UiNode into it; unwired, the input silently used its default. A Brick input's `role` accepted only archetype parts, the clock's parts and `particle_shape`. Now it accepts every inherited role a file can name (`DeclaredInputRole::Inherited`): the clock's parts, `render_size`, the new `render_aspect_ratio`, `current_date` and `tick_progress`. Each is filled by the caller, like the time.

## Alternatives considered

**The aspect ratio as an inherited role of its own, vs a way the Brick reads the render size.** The first sketch kept one inherited value. `role: "render_aspect_ratio"` would give its input the render size's slot (type `ImageSize`, role `RenderSize`), and the Brick's own graph would divide width by height before its code. It assumed inherited inputs have no pin. They do: they are drawn as dimmed pins, on Auto until a wire overrides them (`guidelines/editor.md`). An agent made this mistake for the second time here, so `InheritedRole`'s doc now says it. With the pin visible, the sketch fails twice. The pin named "Aspect" would take an `ImageSize`, so wiring 1.0 to force a square would be refused. And a Brick declaring both `size` and `aspect` would show two pins sharing one parameter, since a graph merges the slots of one role (`HirGraph::role_parameter`), so a wire into one would change the other. `InheritedRole::RenderAspectRatio` is a `Number` with a pin of its own, and a wire into it overrides only it.

**No `render_inverse_aspect_ratio`.** The user proposed it to spare the shader a division. That division is by a value the same for every pixel, so it costs nothing. And a role per arithmetic form of the render size would keep growing: pixel size, half size, and so on.

**A slot of the role's exact type, read by the Brick as its declared type, vs relaxing `Role::accepts`.** `{id: "size", type: "Size2D", role: "render_size"}` lets the code read a `vec2f`. Letting a `Size2D` slot play the render size (`Role::accepts` taking any type the role's value converts into) would break the callers. `connect_role_inputs` and the role passing skip a pin whose type is not exactly its role's, so the slot would stay unplugged. Instead the slot is the role's own (`InheritedRole::input_contract`) under the declared id (`DeclaredInput::inherited_slot`). The declared type must be one the role's value reads as without change (`SubtypeReading::Kept`: an `ImageSize` as a `Size2D`, an `IntVector2` or a `Vector2`). The conversion is inserted inside the Brick's graph, where its parameter meets its code. Callers never see it.

**Keeping the ratio in step with the render size.** An aspect ratio that disagrees with the render size it comes with is a bug nobody would trace. Two places give the ratio:
- The drivers (the editor, the tests app) fill it from the render size they hold (`ImageSize::aspect_ratio_f64`). The tests app derives it from whatever render size the test gives.
- `connect_role_inputs`, which every site connecting role pins goes through, derives a role from the one it follows (`InheritedRole::derived_from`): a call whose render-size pin is plugged with something other than its caller's render size gets its aspect-ratio pin computed from that size, and a format building a graph against hand-made `RoleProducers` (ISF's Side by Side, a persistent buffer's read) gives only the render size, the ratio computed from it where a pin reads it.

The first version had a `RoleProducers::with_render_size(graph, size)` adding the ratio beside the size, with a debug assertion refusing the size alone. Dropped in review: it added the division to the graph at every such site, read or not, and left the consistency to a rule each new site had to follow.

Two other ways were considered:
- The runtime deriving the root's ratio from the driver's render size (`asked_arguments`). That is a single point, but every driver's exhaustive match on the roles would still need an arm for it, one that could never run.
- Lowering the ratio away: every reader reads the render size and divides. That is always consistent, but the aspect-ratio pin could take no wire of its own, since its callee would have no parameter of that type.

The rule's one gap: `pass_roles_callees_read`, on the `IrGraph`, gives a callee the roles it reads that its interface does not list from the caller's own parameters, without deriving. A call overriding the render size does so through a pin of the callee's interface, so this is not reached today.
