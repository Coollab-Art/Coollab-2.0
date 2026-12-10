# Particle Constraints and Collision

*2026 November 26*

Step 8d of the particle plan let a constraint read its neighbours: a system with one cuts its update after integration, builds a second grid on the predicted positions and runs its constraints in passes of their own, iterated as many times as a rule asks; Particle Collision is its first rule. Its review round checked the physics.

## Alternatives considered

**Jacobi iterations through fresh copies written at the grid index, vs refreshing the cell-order copies with a pass per iteration, vs Gauss-Seidel in place.** Every pass after the cut runs in grid order, so the index a particle writes its next copy at is the one it was invoked at: each pass reads one consistent state whatever the invocation order, with no extra pass. In place, the result would depend on which invocations ran first, breaking the "same sum on every run" the grid exists for.

**The update cut only when a constraint reads neighbours, vs always.** A system without a neighbour constraint keeps one kernel, looping its iterations inside it; only a neighbour constraint needs the grid rebuilt on the predicted positions between integration and the constraints. The passes are unrolled into the graph, so a rule's `iterations` is capped (`MAX_ITERATIONS`, 16) to bound the graph's growth; a repeat op planned once would lift it.

**Touching neighbours, a reach the GPU computes - the ~~largest size~~ largest extent alive - vs a radius input.** Collision's reach is the particles' size, so a pass reduces the ~~largest one~~ largest extent alive (its size, or a Box's diagonal, `extent_of`) into the cell size (`atomicMax` on its float bits, order-independent); written `needs: [{neighbors: {reach: touching}}]` beside a radius reach. It is folded to a constant when nothing writes the size, and computed once when a fixed population's sizes are given at birth. One outsized particle makes every cell hold nearly every particle: a size-levelled grid is left as a TODO.

**A neighbour walk from the cell a particle was sorted into, vs around its current position.** In a pass after the first, a particle that crossed a cell boundary would see a neighbour that could not see it: a one-sided push, injecting momentum. Walking from the sorted cell keeps visibility symmetric; cells not rebuilt between passes stay the accepted shortfall.

**Collision's velocity changed once, after the last pass, by the total of its pushes, vs per push inside the iterations, vs derived at the system level from the total change of position.** Per push, Bounce in Bounds reflected and scaled each push as if it were motion. ~~From the total change of position, Bounce in Bounds' own mirror would count twice, since it also reflects the velocity. Collision accumulates its pushes in a private attribute and its `evolve` adds them over `dt` once (`add`, composing with other velocity writers) - the position-based-dynamics velocity, inelastic.~~ The pushes a wall undid then counted as velocity: the step now derives the velocity from the total change of position, no constraint writes velocity, and Bounce in Bounds bounces in its `evolve` (`346-Particle Velocity Derived from Constraints.md`).

**Hard constraints on neighbours before the other hard ones, derived, vs ordered by instance id.** By id, the order UiNodes were placed decided whether Collision or a boundary ran last, so one scene built in another order behaved differently; a boundary must hold at the end of the step, so it runs last.

**Coincident particles part along a direction hashed from the pair, vs along x.** Along x, a burst at one point spread into a line; the hashed direction (`hashed_direction`, signed by `element_id` order) is deterministic, opposite for the two, and isotropic.

**A minimum rate of 60 Hz declared by Collision, vs a tip.** Leftover overlap grows with the square of the step against a fixed number of passes, so a pile settled differently at 30 fps than at 144.
