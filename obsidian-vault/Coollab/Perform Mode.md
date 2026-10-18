Enable this mode automatically when a [[Render Output]] is active
- [ ] Disable [[Autosave]]
- Reframe as a **Play mode** (Unity-style), to decide in its own design session - see [[Variable]] for authored vs performed values, [[Render Output]] for the frame loop, [[Coollab Player]] for a separate process, and [[Task]] for what the task system already assumes of it (no user jobs, background work cancelled):
	- Immediate mode stays for patching (MIDI-learn a slider and move it right away). Play opens the proper fullscreen outputs, turns the optimizations on, warms up every scene first (with a progress bar), refuses exports, and Stop returns the live values to the authored ones.
	- Output windows must stay openable outside Play, marked "not on air": [[Mapping]] and projector calibration need them while patching. Only fullscreen on-air requires Play, so nobody forgets to enter it before a show.
	- Entering Play while an export runs: cancel the export or stay out of Play, never pause (a paused export keeps its VRAM). Starting an export while in Play is refused, with "leave Play mode to export" as the proposed fix.
	- Should hot-reload stay on during Play? Cf. the open question in [[Roadmap Dev]]; a reload never swaps in an instance that hasn't been warmed up, so it can't stall a frame either way.
