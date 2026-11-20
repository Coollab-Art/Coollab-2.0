[[Compiler]]

`DtnMathExpression` speaks floats only, so every integer computation in a graph round-trips through it: `DtnConvertTo::<DtyNumber>` (or an integer connected straight into the expression, a subtype the compiler converts) -> expression -> `DtnConvertTo::<DtyInteger>` rounding (`KindConversion::NumberToInteger`). Three nodes for what is one integer operation.

- Live users: `DtnAllInOneComputePass`'s invocation -> workgroup ceil-div (see [[Compute Shader]]), and ISF's render-size expressions (`DtnIsfRenderSizeExpression`).
- **The correctness cliff is gone.** It used to be at 2^24, where `f32` stops representing every integer, and a ceil-div past it came up a whole workgroup short. `Value::Number` is now f64, exact to 2^53 - past the entire `u32` range - so the round-trip is exact for every count a dispatch or a render size can hold. `the_workgroup_count_never_under_or_over_dispatches` now covers the full range rather than stopping at the old ceiling.
- So what remains is **ergonomics, not correctness**: three nodes to divide two integers, and a float type in the middle of an integer computation.
- Open: does `DtnMathExpression` grow an integer mode (its pins are typed from the expression, so they could be typed `Int`), or does a separate integer node appear? The first keeps one expression vocabulary; the second avoids making every existing math pin ambiguous. Simpler than it was - there is only one integer type to support now, not a signed and an unsigned one.
