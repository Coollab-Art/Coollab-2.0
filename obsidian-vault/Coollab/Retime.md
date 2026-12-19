The Time plan: what the Slots plan deferred about [[Time]] (its step 4b3, 2026-11-18), waiting for a user. Time already reaches a scene as clock roles (`250-Clock Roles.md`), the root's play, pause, speed and jump exist (`354-Preview Playback.md`), and a [[Switcher]] clip runs on a clock of its own (`371-Switcher Scene.md`).

## Retime

- A HirNode turning a clock into a clock: the clock roles in, a `speed`, the clock roles out, accumulating `frame_delta x speed` in a state kept per call path, so an animated speed never makes time jump (`Time.md`'s "the timer has its own internal time"). Speeds compose: the root at x2 over a Retime at x0.5 runs at normal speed.
	- `time_jump` and `frame_rate` pass through; `frame_index` counts its own frames.
	- Built on the state reads and writes, with small time ops (adding and scaling a `Duration`), since nothing does time arithmetic on the GPU-free path yet.
	- Its outputs plug into a scene's clock pins, overriding the forwarding.
- **Settled:** the user-facing Time UiNode outputs one Clock (a Bundle, one wire), lowered to a hidden Retime with a clock in and a clock out.
- **Settled:** a Clock plugs into a `TimePoint` by structural matching, into a Number by the wire's conversion.
- **Settled:** the update rate stays on the UiNode placing a scene, never on the Time UiNode: a clock cannot make its reader tick (`251-Fixed-Rate Calls.md`).
- **Leanings:** retimed time starts at the caller's time; a jump restarts it from the caller's new time; speed is at least 0.
- **No per-UiNode speed**: something runs at another speed when it is fed a retimed clock. That is also how a Switcher clip would get a speed of its own ([[Image Switcher (Launchpad Node)]], [[MIDI]]).
- A first graph test: an ISF at speed 0.5 shows at frame 60 what it shows unretimed at frame 30.

## Also in the Time plan

- **Posterised time**, a Retime mode ("steps"), made explicit: the update rate is about state, not time, so a time-animated colour stays smooth while what it colours steps at 1 Hz.
- **Loops** of time.
- **The date's Timeline mode**: a start date plus the root's `current_time`, so the date follows the speed, pause and seeks for free, and exports and tests are deterministic for a date-dependent scene. A Date UiNode in Timeline mode inside a scene reads that scene's `current_time`, so a Switcher's Restart or a Retime applies to its date too. The Real mode stays the wall clock.
	- Parked: a date speed other than time's; a Retime before a Timeline-mode Date UiNode already gives it.
	- Open, leaning no: whether Real keeps an offset (`Time.md`'s "50 years ago"). A fixed past date that runs is Timeline mode with a start date, and another city's time wants a time zone, not an offset.
- The editor's "Update rate" field: not wanted for now (`TODO(Time)` on `UiNode.update_rate`).
