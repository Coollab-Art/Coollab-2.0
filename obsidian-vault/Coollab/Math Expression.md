`DtnMathExpression` / `OpMathExpression`, evaluated by the `meval` crate. See also [[Integer Math Nodes]], [[ISF]].

- Replace `meval` with a maintained evaluator. meval 0.2.0 is its latest release and hasn't had one since 2017, and it depends on `nom` 1.2.4, which every build warns a future Rust will reject - so one day it stops compiling.
	- Candidates: `evalexpr`, `fasteval`, `exmex`. `fasteval` was rejected in `9-ISF Render Size Expressions.md` as having more than we need and a bigger dependency; re-weigh that against meval being dead.
	- Constraint: no expression may change meaning (operators, precedence, built-in functions, float semantics) - ISF render-size expressions are compared against reference renders.
	- Bonus: meval's compiled closures hold an `Rc` (not `Send`), which is why `OpMathExpression` re-parses its expression on every evaluation. An evaluator whose compiled form is `Send + Sync` could parse once.
	- An integer mode ([[Integer Math Nodes]]) is easier if the new evaluator isn't float-only - worth checking when choosing.
	- A number typed into the editor's number widget is an expression too (`number_widget::evaluated`, `1e3`, `46/3`, `pi*2`), read by meval so it agrees with the Math expression node on syntax: replace both together, or they start disagreeing (`299-Number Widget.md`).
