How long [[Compiler]] takes to turn a graph into a `RtFunctionDesc`. Distinct from [[Benchmarking]], which times rendering. It matters because the editor recompiles on every graph edit, so this is interactive latency rather than a batch cost.

- Nothing here has ever been profiled - we have no idea where the time actually goes. **Measure before optimizing anything below.** Raised 2026-08-08 while looking at [[DtnGeometryPass]] reflecting its shaders once per mesh.
- Suspected costs, in guessed order, none confirmed:
	- Each [[ISF]] node parses its own GLSL and round-trips it through naga to WGSL. Per node, and unavoidable per node - but it is the biggest single suspect.
	- An N-mesh model expands N identical shader modules, bind-group layouts and render pipelines, so wgpu compiles N identical pipelines at instantiate time. Wants [[CSE (Common-Subexpression Elimination)]] in the optimize phase, not a knob on the node - see `141-Geometry Pass Node.md` and the `TODO(Compiler)` in `dtn_geometry_pass.rs`. Probably dominates the frontend entirely, since a pipeline compile is a driver-side shader compile.
- Already ruled out as negligible, don't re-litigate: parsing a *constant* vertex shader per node (now a `LazyLock`), and re-reflecting a geometry pass's shaders per mesh (now a clone of one configured pass). Both were sub-millisecond; see the honest accounting in `141-Geometry Pass Node.md`.
- Is a compile-time number worth adding to the test runner the way `--benchmark` reports render time? Would give regressions somewhere to show up, but only once we know it's worth watching.
