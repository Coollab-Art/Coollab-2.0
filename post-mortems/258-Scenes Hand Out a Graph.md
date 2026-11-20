# Scenes Hand Out a Graph

*2026 November 19*

A scene format compiled itself: `SceneFormat::compile` built an `IrGraph` and ran `codegen` on it, and a gated body did the same through its container. The conversion pass of `254-Encodings as Contracts.md` runs between expansion and codegen, inside `compile_unit`, so ISF, Shadertoy and every gated body skipped it: an image arriving in an encoding their reader did not accept reached the shader unconverted. Now a format hands out a `DataGraph` (`SceneFormat::build_graph`, its warnings beside it), a callee builds the DataNode it compiles (`Callee::new` takes a build closure), and `compile_unit` - expand, then `insert_conversions`, then codegen - is the only way to a `Module`: codegen is crate-private.

## Alternatives considered

**A format hands out a graph, vs a format calling `compile_unit` instead of codegen.** The narrow fix was each format calling the right function. The user asked why a format should compile at all rather than "just handing out a data graph": a format that compiles must know every pass the compiler runs between expansion and codegen, and the next pass added would be skipped the same way by whichever format forgot it. A format now only says what its scene is; the compiler owns every phase. The compile still runs in the callee's task, so an ISF's passes still compile in slices (`230-Scene Compiles as Tasks.md`): building the graph is what the format awaits, compiling it is the compiler's, in the same task.

**Uniform conversions folded into the conversion pass, vs a pass of their own.** `ir/uniform_conversions.rs` converted uniform fields in codegen, the one place a format's graph and a Coollab graph both went through. With one entry point there is one pass to extend: `insert_conversions` runs the image and value encodings, then the uniform fields.

**Cost accepted, then removed.** Every colour texture an ISF samples went through a conversion checked at runtime, a pass-through when the image already fit, since the pass did not yet read what a producer declares. Step 12b's resolver (`260-Generic Interfaces.md`) reads it, and an ISF chain has no conversion at all.
