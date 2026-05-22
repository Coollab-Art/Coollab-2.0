A MIDI Clock is a steady tick stream sent over [[MIDI]] to synchronize tempo between devices: 24 ticks per quarter note (PPQN), inferred BPM from inter-tick interval, plus transport messages (Start, Stop, Continue, Song Position Pointer). Simplest sync protocol in MIDI - no absolute timecode, just "here's the beat" (cf MTC which carries SMPTE position).

## Why receive one in Coollab

- VJing / live performance: lock strobes, flashes, beat-driven distortion, color cycles to the DJ mixer or DAW's beat instead of drifting. The obvious primary use case, and pairs with [[Grab audio when VJing in a club]].
- Expose `beat` / `bpm` / `bar_phase` as variables (similar to how [[Time]] is exposed) so nodes can do `sin(bar_phase * TAU)` for bar-pulses or trigger effects on downbeats. Way more musical than oscillating every N seconds.
- Tempo-synced animation: author durations in beats ("fade over 4 beats") and they auto-follow tempo changes.
- Transport-aware rendering: Start/Stop/Continue lets visuals freeze when the music stops, resume from the right phase, reset on song change.
- Complements audio-reactivity ([[Audio Analysis]], kick detection): MIDI Clock gives the metric grid (where beats *should* be), audio gives the actual energy. Together: "snap the kick-triggered flash to the nearest 16th note".

## Open questions

- How does this relate to [[BPM Sync]]? MIDI Clock is one tempo source among several (tap tempo, OSC, manual BPM dial, audio-derived BPM detection) - the BPM Sync system should arbitrate between them.
- Is beat/bar_phase a new [[Variable]] type with auto-increment (like the proposed Time type in [[Time]]), or does it piggyback on Time variables with a "tempo" modifier?
- Where does MIDI Clock plug in architecturally? Same input layer as MIDI controllers ([[Controller Hardware (MIDI, etc.)]]), but the output isn't a control value - it's a clock that drives a global variable. Probably needs its own path.
- Runtime should stay agnostic (cf [[Variable]] system rethink for MapGyver/Chataigne reuse): the tempo-synced variable type lives at the Runtime level, the compiler/UI decides to feed it from MIDI Clock.
- Tradeoff: high-value for the VJ/live niche, low-value for casual generative-art users. Probably gated behind enabling a MIDI device.
