# Frame Time Without the GPU Wait

*2026 November 16*

The tests bench timed a frame from its step until the GPU had run it (`Runtime::wait_until_idle`). For an animated test most of that was the wait: on `isf/generator/cloud_eleven`, 0.65 ms of a 0.9 ms steady frame was `Device::wait`, against a few dozen µs of deciding and recording and about 0.015 ms of the GPU's own work. The wait swung up to 4x between runs of one build, with the GPU's clocks or power state, and the samples of one run agreed with each other, so `--compare` - and `--ab`, whose processes each land in their own clock state - reported the swing as a significant change: the keys kept across pulls (`244-Keys Kept Across Pulls.md`) showed animated tests 20-240% slower, while their scopes said deciding went from 5.5 to 2 µs a pull and the wait was unchanged. Now each frame phase is timed on the CPU, from the step until the frame is submitted, and on the GPU by its timestamps (`benchmark::FrameMeasurement`); the wait at the frame's end is not timed. A readback inside the pull still waits for the GPU in the CPU time: a test reading back mid-frame keeps that part of the swing. Two runs of the ISF generators in a row now agree on their steady frames' CPU medians to about 0.01 ms, where they swung by 2x.

## Alternatives considered

**Measure the frame's own work, vs stop benchmarking effects that fast.** The user's question: below a millisecond, a percentage mostly measures noise. Rejected because the noise was not the effect's size but the wait, which a 2 ms effect pays too, and because a fast effect is where a cost added to every pull shows (the eviction's idle check on `graph/math`, `241-Cache Eviction by Age.md`), a cost a live set pays once per layer. A higher floor than the 0.05 ms the comparison already applies would not have helped either: the swings were 0.1-1 ms.

**Two series, vs several runs per report.** Running each test in several processes and comparing their medians would average the clock states out, at several times the bench's 20 minutes, and still time something neither side controls. The CPU series stays meaningful at 20 µs; the GPU series comes from timestamps, which no clock state between frames moves.

**The editor bench renamed, not split.** Its scenarios time an action on the UI thread and never wait for the GPU (the editor only polls the device), so its one series is the CPU's, renamed `ScenarioMeasurements::cpu`. A GPU series there would only repeat the preview's pulls the tests bench measures, and egui draws nothing on the GPU headless. Decided with the user.
