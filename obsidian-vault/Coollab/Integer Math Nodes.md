[[Compiler]]

`DtnMathExpression` speaks `f32` only, so every integer computation in a graph round-trips through it: `DtnConvertTo::<DtyFloat>` -> expression -> `DtnConvertFloatToUint`. Three nodes for what is one integer operation.

- Live users: `DtnAllInOneComputePass`'s invocation -> workgroup ceil-div (see [[Compute Shader]]), and ISF's render-size expressions (`DtnIsfRenderSizeExpression`).
- The round-trip is exact up to **2^24** and **wrong above it**: `f32` cannot represent every integer past 2^24, so `2^24 + 1` rounds down before the division and the ceil-div comes up a whole workgroup short - silently leaving the tail unwritten. Below that it never rounds the wrong way (IEEE division is correctly rounded, and a non-multiple stays at least `1/divisor` from an integer). Pinned by `above_the_f32_ceiling_it_under_dispatches`, which starts failing once this note is acted on - that is the reminder to delete it.
	- Currently unreachable: it needs a >16.7M-invocation 1D dispatch, so storage buffers we don't have. The margin is thinner than it looks though - wgpu's default `max_compute_workgroups_per_dimension` (65535) times a 256-wide workgroup is 16,776,960, just **256 short** of the cliff, and we request `adapter.limits()` rather than the defaults.
- Open: does `DtnMathExpression` grow an integer mode (its pins are typed from the expression, so they could be typed `Uint`), or does a separate integer node appear? The first keeps one expression vocabulary; the second avoids making every existing math pin ambiguous.
