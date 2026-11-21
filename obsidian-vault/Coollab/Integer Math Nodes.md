[[Compiler]]

`DtnMathExpression` speaks floats only, so every integer computation in a graph round-trips through it: `DtnConvertTo::<DtyNumber>` (or an integer connected straight into the expression, a subtype the compiler converts) -> expression -> `DtnConvertTo::<DtyInteger>` rounding (`WireReading::NumberToInteger`). Three nodes for what is one integer operation.

- Live user: ISF's render-size expressions (`DtnIsfRenderSizeExpression`). The compute pass's invocation -> workgroup ceil-div no longer is one: invocation counts are a `Count`, which the runtime divides itself (on the GPU for a count only known there, `CountData::dispatch`).
- **The correctness cliff is gone.** It used to be at 2^24, where `f32` stops representing every integer. `Value::Number` is now f64, exact to 2^53 - past the entire `u32` range - so the round-trip is exact for every value a render size can hold.
- So what remains is **ergonomics, not correctness**: three nodes to divide two integers, and a float type in the middle of an integer computation.
- Open: does `DtnMathExpression` grow an integer mode (its pins are typed from the expression, so they could be typed `Int`), or does a separate integer node appear? The first keeps one expression vocabulary; the second avoids making every existing math pin ambiguous. Simpler than it was - there is only one integer type to support now, not a signed and an unsigned one.
