# Preview Playback

*2026 December 11*

The preview always played: no pause, speed, seek or reset but the palette's Restart, and a Duration or a Time Point input could not be edited in the Inspector. A bar under the preview now plays and pauses it, sets its speed, resets it and shows its time, dragged or typed with units, the same duration field editing Durations in the Inspector. Each control is a command (`command/commands/preview/`), and the playback is the preview clock's (`editor_state/preview_clock.rs`).

## Alternatives considered

**Reset is the existing Restart, not a new Time Reset event.** Restart already sets the clock to frame 0 and empties the state, and an empty state starts everything fresh (Every fires on its first step), so an event would tell a scene nothing it doesn't already learn.

**Paused is not stepped, not stepped at a zero delta.** A step is what advances state, and a feedback pass applies itself once per step whatever its delta, so a zero-delta step does not freeze. A paused preview renders without stepping; the value edits a step would apply first are applied alone (`Simulation::apply_value_edits`), so an edit still shows, and a simulation never stepped is stepped once so it has something to show.

**A pause freezes the state, not the live inputs.** The audio input re-reads its device at render and the date is taken each frame, so they keep moving while paused. Sampling each at the step would freeze them for free, but the user judged it too much for now: left to rediscuss, a `TODO(Time)` at each and in `Time.md`.

**Speed strictly positive, pause the one way to stop time.** The speed's drag is logarithmic and can't reach 0 (the user's point), so its domain is `> 0` with no upper bound; reversed time stays out. `NumberWidget` clamps a typed 0 into the domain like any field; the `SetSpeed` command refuses one.

**A backward drag is a jump, not a negative delta, nor a replay.** Dragging the time forward steps the simulation by the change, as Coollab 1 did, playing or paused, with no cap: a particle system already substeps at its minimum rate. A negative delta would run every rule backward - a spawn at a negative rate, lifetimes growing back, dead particles staying dead, a feedback that can't rewind - a half-rewind disagreeing with the time field. So a backward drag, like a typed time, jumps: the clock takes the time with `time_jump` set, the state kept. Replaying from 0 to the target, as an export does, is the right rewind, for later (`TODO(Time)` at the backward branch, `Timeline.md`).

**The time, speed and play state are per user, never in the document.** The document is shared with collaborators, whose previews play on their own. The view is a file per project in the machine's app data (`project_views/<stable hash of the project id>.json5`, `project/view.rs`), not under the project's id itself (a hand-edited id could hold a path separator), versioned by `persistence`. Per machine, not per person: following a person across machines would need the synced folder to know who is who, out of proportion for a playhead.

**Reopening starts a fresh clock at the saved time, not a jump.** The state is fresh anyway, so there is nothing for a jump to tell; opening any project now resets the clock, where the previous project's time used to carry over.

**A playing time is no change to save; it is flushed when the project closes or the app quits.** The view's saver is a `Trigger` settling 1 s after its last arming. Armed each frame the time moved, it never settled: CI's editor tests waiting for the editor to settle hung, as would the app's exit. So the time is saved with the next real change (a pause included) and flushed once on closing or quitting (`same_but_for_a_playing_time`, `project.rs`).
