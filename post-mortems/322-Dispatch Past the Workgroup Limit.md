# Dispatch Past the Workgroup Limit

*2026 December 5*

A particle kernel dispatched one workgroup of 64 per 64 particles along x only, and a GPU runs at most `max_compute_workgroups_per_dimension` workgroups per dimension (65535 at least), so a system was capped at about 4.19 million particles - below the 10 million step 4c's bench was to measure. Found at step 4c's review.

## Alternatives considered

**Folding the workgroups into (x, y), vs capping a system's count.** Refusing past the limit with a user error would be the smallest change, and keeps every kernel's index `id.x`. But 10 million particles is a target of the plan, not an edge case, and the limit is per dimension, not on the total. A compute pass now says what it does past the limit (`WorkgroupsPastLimit` on `OpComputePass`): `Refused`, for a pass whose shader reads its invocation's x alone, or `SpreadOverY`, which spreads the workgroups over as many rows along y as they need, direct and indirect dispatches alike (`runtime/src/gpu/dispatch.rs`). Every per-particle entry point - the kernels, the pool's passes, the neighbour grid's, the drawn particles' - computes its index as `id.x + id.y * num_workgroups.x * 64` and bounds it by its count, which the last row runs past. The 10 million particle bench needs about 156k workgroups, and runs.

**The choice on the pass, vs every pass folding.** A pass whose shader was not written for it would read only `id.x` and silently run a fraction of its elements; folding only where the shader asks for it keeps such a pass refused rather than wrong. `HirAllInOneComputePass` reads the choice off its shader: an entry point taking `num_workgroups`, a row of invocations per workgroup, is spread, any other refused; the particle kernels write that entry point, its index included, from one constant (`SPREAD_ENTRY_WGSL`). Nothing yet checks that a shader taking `num_workgroups` computes its index from it (vault `Particle.md`).
