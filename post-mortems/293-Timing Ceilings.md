# Timing Ceilings

*2026 November 23*

The timing budgets were the measures of one day, with tolerances from their noise (5 to 60%), and every one over failed the verification. A week later every editor frame scenario was about 1.8x its budget; part of it the machine, the rest a real regression of the idle frame (0.87 to 1.5 ms, allocations 2.35x, `Benchmarking.md`) - while the editor stayed fluid. Budgets that fail on what no user feels get raised by reflex, and the warning stops meaning anything.

## Alternatives considered

**Two thresholds per timing, vs one.** A timing fails only past its ceiling, the most we call tolerable (an idle or gesture frame 8 ms, a large paste 2 s), and is reported as drifted past its baseline's tolerance, now 50% at the least. The user proposed ceilings alone: warned only once performance is a problem. Rejected alone, kept as the failing half: by the time a ceiling trips, the slowdown is many small regressions spread over hundreds of commits, with no one commit to find, where the baseline's drift names a window of days while bisecting is still cheap - finding the idle frame's regression took building a week-old revision. A baseline that fails, the old regime, was rejected: noise and the machine's state trip it, and what it flags is rarely worth stopping for.

**Ceilings written by hand and the same on every machine, vs recorded per machine.** A ceiling says what a user tolerates, which no machine measures; it sits in `[ceilings.<group>]`, outside the machine sections, and `--update-budgets` never touches it. A slower machine nearer its ceilings is the point: it is where the user would feel it first.

**Memory keeps one threshold.** Heap and allocation counts are close to deterministic and CI checks them on every run: a ratchet that fails costs nothing there and catches a leak at its commit.

**The suite's groups have no ceiling yet.** A group's total of steady frames stands for no single wait a user has; a ceiling comes with a test that does (a scene's frame).
