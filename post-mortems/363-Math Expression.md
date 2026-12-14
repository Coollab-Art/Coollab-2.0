# Math Expression

*2026 December 14*

Step 11 of the library plan. Coollab v1 had a Math Expression node; v2 needed one placed from the nodes menu, beside the Math Bricks generic over a new bound, `GenericBound::Arithmetic` (the numbers and vectors of floats). It became `UiNodeKind::Expression` (`scene-formats/coollab/src/expression.rs`): a line of WGSL typed on the UiNode, each name it reads a Number input, placed as the Brick it makes. Decided with the user on 2026-12-14.

## Alternatives considered

**WGSL, vs an evaluator of its own on the CPU, vs both.** The user asked whether to have both. An expression compiled to WGSL is a function like any Brick's, spliced into shader code, so it runs per pixel and lifts onto images. A CPU evaluator (`HirMathExpression`, which evaluates the ISF render-size expressions) would give every expression two meanings - f64 vs f32, NaN, integer division - and a value of WGSL code feeding a CPU-read input is refused for every Brick today (`Refusal::SingleValueOfCode`, `308-Called and Inlined Scenes.md`): solving that once, by running WGSL on the CPU or by a readback, serves the expression too. WGSL only.

**The text kept on the UiNode, vs a hidden scene of the project the UiNode places.** A hidden scene reuses the scene machinery whole, but a scene listed nowhere needs its own lifecycle: deleted with its UiNode, copied when the UiNode is duplicated, kept coherent through undo. The user picked the UiNode ("cleaner"). Its Brick is then made by the code, not by the project: the scene a graph places for it is built from the text, under a session hash of the declaration (`SceneId`'s doc allows that for a scene no project stores), and cached on the declaration (`ExpressionDeclaration::scene`, an `Arc<OnceLock>` its clones share) so the many interface questions of one compile build it once. A new `UiNodeKind` variant bumps the document format to 7. The review proposed deriving each expression's scene into the project's `Scenes`, so every site borrows it as any scene's; rejected while `UiNodeKind::scene` means "the project's entry it places" to the editor (copies, dependencies), which an expression has none of - `UiNodeKind::places_a_scene` is the one question the lowering asks instead.

**Its output type picked in a dropdown, vs inferred from the code.** Inferring needs a naga parse and validation on the UI thread, where a Brick's interface deliberately parses no WGSL, and cannot tell the ValueType anyway: `vec2f(a, b)` is a Position2D, a Displacement2D or a Vector2. The user picks among the arithmetic types, Number by default.

**The Brick written as text and parsed back, vs built from data.** The review proposed a structural constructor of a Brick, which would drop the JSON5 round trip and the refusal of a backtick in the code. Kept as text: the cache makes the parse a one-off, and the text is what a "save as a Brick file" command would write.

**The WGSL words an expression may not name taken from naga** (`compiler::is_wgsl_word`, its reserved words and built-in identifiers), vs a hand-kept list. The first version listed the builtins by hand and missed most of them (`dpdx`, `bitcast`, the reserved `loop`), which became inputs and failed later in the compile.

**Math operations listed in the Math tab by their generic bound, vs an explicit category.** An effect on numbers is listed with the images it lifts onto (`339-Shapes Tab and Type Colours.md`), which would have put Add and Clamp among the image blends and modifiers. A main pin generic over `Arithmetic` lists an entry in Math (`spots.rs`, `MainPin::has_arithmetic_bound`). The review raised that a future non-math Brick generic over that bound would land in Math too; the user kept the bound.
