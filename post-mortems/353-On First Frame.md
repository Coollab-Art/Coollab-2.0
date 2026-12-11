# On First Frame

*2026 December 11*

User report 2026-12-09-6cbd7d58 showed Spawn from Table spawning its whole Table at every frame, which the user found unintuitive. Decided with the user: Spawn from Table leaves the Add-node menu, Spawn from Image replaces it, and a spawner spawns on an event, at the start unless the user wires in another.

## Alternatives considered

**"At start" as an ordinary event scene used as a picker default, vs a new kind of default meaning "unwired = at start".** The first plan was a special Event default (`"at_start"`), parsed in `slots`' `DeclaredInput` and plugged by the particle lowering and the scene wiring, OR-ed with the stored read so the Inspector's Trigger button kept working. The user proposed instead an event scene, On First Frame, that Spawn Burst's `burst` and Spawn from Image's `spawning` name as their `widget: "function"` default - the same mechanism as a shape input defaulting to a Disk. The default is then visible and swappable in the picker, any wired event overrides it, and no kind of default exists for Events alone.

**The Trigger button lost on such inputs, accepted.** The Inspector's Trigger button fires an unwired event through its stored read; an input plugged by a default scene has none, so the button goes. The user accepted it ("agreed for a"); a manual trigger comes back as a Button event scene (`Event.md`).

**A built-in scene, not a Brick.** A Brick's WGSL neither reads the clock (`ValueRole::verify_read_by`) nor produces a CPU Event, so On First Frame is a built-in scene beside Every and Flip Flop, with a stable id (`events.on_first_frame`) since projects name it.

**A state seeded true, vs the clock's step index being 0.** The plan read `Clock(StepIndex) == 0`. It is a Bool state instead, seeded true and written false: it fires on the first step *it* runs, so a spawner placed into a running simulation spawns too, as well as after a restart; a recompile keeps the state, so an edit does not respawn. Whether an edit should respawn is left open in `Event.md`.

**Spawn from Table unlisted, vs reworked onto an event.** Its entry stays among `intrinsic_ui_node_entries()`, unlisted (`IntrinsicUiNodeEntry::listed`): the menu no longer offers it, a command still places it by its id, and the kind, its lowering and its tests stay, so a project placing one still opens. Spawn from Image covers the common case with dedicated inputs (an image, a count, an area): particles at random points weighted by opacity, by rejection sampling with bounded tries keeping the most opaque candidate. The fireworks use case (a deaths Table into a spawner) has no listed spawner until one comes back (`Particle.md`).
